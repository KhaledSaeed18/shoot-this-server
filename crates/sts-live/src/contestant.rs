//! One server on the range, with an unshot twin that says what the right answer
//! would have been.

use crate::json;
use sts_core::site::SITE;
use sts_core::{Memory, Outcome, Plain, Rng, serve};

/// Rounds a broken server stays on show before a fresh one takes its place.
const SHOW_STOPPED: u32 = 200;
const SHOW_LYING: u32 = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    Fine,
    /// It has sent at least one wrong reply and does not know it.
    Lying,
    Stopped(String),
}

/// A request, the reply it got, and the reply it should have got.
#[derive(Clone, Default, PartialEq, Eq)]
struct Shown {
    path: Vec<u8>,
    reply: Vec<u8>,
    expected: Vec<u8>,
}

impl Shown {
    fn new(request: &[u8], reply: &Outcome, expected: &Outcome) -> Self {
        let path = request.split(|&b| b == b' ').nth(1).unwrap_or_default();
        Shown { path: path.into(), reply: text(reply).into(), expected: text(expected).into() }
    }

    fn json(&self) -> String {
        let right = self.reply == self.expected;
        format!(
            "{{\"path\":{},\"reply\":{},\"expected\":{}}}",
            json::bytes(&self.path),
            json::bytes(&self.reply),
            if right { "null".into() } else { json::bytes(&self.expected) },
        )
    }
}

pub struct Contestant<M> {
    label: &'static str,
    memory: M,
    golden: Plain,
    health: Health,
    rounds_broken: u32,
    /// Hits and repairs since this copy started; the rest is since opening time.
    hits: u64,
    answered: u64,
    broken: u64,
    last_cause: String,
    shown: Shown,
    /// What the pages were last told to show.
    shown_sent: Shown,
    /// Whether a fresh copy took over since the last update.
    replaced: bool,
    fresh_hits: Vec<usize>,
    /// The stored bytes, and which of them were damaged, at the last update.
    /// Both are kept because a page may join between two updates.
    last_sent: Vec<u8>,
    damaged: Vec<usize>,
}

fn text(outcome: &Outcome) -> &[u8] {
    match outcome {
        Outcome::Reply(reply) => reply,
        _ => &[],
    }
}

impl<M: Memory> Contestant<M> {
    pub fn new(label: &'static str) -> Self {
        let memory = M::from_image(&SITE.image);
        Contestant {
            label,
            last_sent: memory.raw(),
            memory,
            golden: Plain::from_image(&SITE.image),
            health: Health::Fine,
            rounds_broken: 0,
            hits: 0,
            answered: 0,
            broken: 0,
            last_cause: String::new(),
            shown: Shown::default(),
            shown_sent: Shown::default(),
            replaced: false,
            fresh_hits: Vec::new(),
            damaged: Vec::new(),
        }
    }

    /// One shot covers the same area on every server, so a bigger memory takes
    /// proportionally more hits. A fraction becomes a chance of one more.
    pub fn shoot(&mut self, rng: &mut Rng) {
        let (bits, area) = (self.memory.raw_bits() as u64, SITE.image.len() as u64 * 8);
        let hits = bits / area + u64::from(rng.below(area) < bits % area);
        for _ in 0..hits {
            let bit = rng.below(bits) as usize;
            self.memory.flip(bit);
            self.fresh_hits.push(bit / 8);
        }
        self.hits += hits;
    }

    /// Asks one question and checks the answer. `None` if the server is down.
    ///
    /// Only the range's own questions are put on show. A visitor's text must not
    /// appear on everyone else's page.
    pub fn ask(&mut self, request: &[u8], show: bool) -> Option<Result<Vec<u8>, ()>> {
        if matches!(self.health, Health::Stopped(_)) {
            return None;
        }
        let expected = serve(&mut self.golden, request);
        let outcome = serve(&mut self.memory, request);
        if outcome == expected {
            self.answered += 1;
            if show && self.health == Health::Fine {
                self.shown = Shown::new(request, &outcome, &expected);
            }
            return Some(Ok(text(&outcome).into()));
        }
        if show {
            self.shown = Shown::new(request, &outcome, &expected);
        }
        match outcome {
            Outcome::Reply(_) => {
                self.fail(Health::Lying);
                Some(Err(()))
            }
            Outcome::Crash(trap) => {
                self.fail(Health::Stopped(format!("It {trap}.")));
                None
            }
            Outcome::Hang => {
                self.fail(Health::Stopped("It got stuck in an endless loop.".into()));
                None
            }
        }
    }

    fn fail(&mut self, health: Health) {
        if self.health == Health::Fine {
            self.broken += 1;
            self.rounds_broken = 0;
        }
        self.last_cause = match &health {
            Health::Stopped(cause) => cause.clone(),
            _ => "It sent a wrong page without noticing.".into(),
        };
        self.health = health;
    }

    /// The end of a round: repair, or replace a server that broke a while ago.
    pub fn settle(&mut self) {
        match self.health {
            Health::Stopped(_) => {}
            _ => {
                if let Err(trap) = self.memory.scrub() {
                    self.fail(Health::Stopped(format!("It {trap}.")));
                }
            }
        }
        let patience = match self.health {
            Health::Fine => return,
            Health::Lying => SHOW_LYING,
            Health::Stopped(_) => SHOW_STOPPED,
        };
        self.rounds_broken += 1;
        if self.rounds_broken >= patience {
            self.memory = M::from_image(&SITE.image);
            self.golden = Plain::from_image(&SITE.image);
            self.health = Health::Fine;
            self.hits = 0;
            self.replaced = true;
        }
    }

    /// What never changes: how the stored bytes are laid out, as runs of
    /// `[region, length]`.
    pub fn layout(&self) -> String {
        let mut runs: Vec<(&str, usize)> = Vec::new();
        for byte in 0..self.memory.raw_bits() / 8 {
            let kind = if self.memory.is_check(byte * 8) {
                "check"
            } else {
                SITE.region_of(self.memory.locate(byte * 8))
            };
            match runs.last_mut() {
                Some((last, length)) if *last == kind => *length += 1,
                _ => runs.push((kind, 1)),
            }
        }
        json::list(runs.iter().map(|(kind, length)| format!("[\"{kind}\",{length}]")))
    }

    /// Everything a page needs to start drawing, valid until the next update.
    pub fn snapshot(&self) -> String {
        format!(
            "{{\"label\":\"{}\",\"layout\":{},\"bytes\":{},\"shown\":{},{}}}",
            self.label,
            self.layout(),
            json::list(&self.last_sent),
            self.shown_sent.json(),
            self.status(),
        )
    }

    /// What changed since the last update.
    pub fn update(&mut self) -> String {
        let raw = self.memory.raw();
        let changes = raw.iter().zip(&self.last_sent).enumerate();
        let changes = changes.filter(|(_, (new, old))| new != old);
        let changes = json::list(changes.map(|(i, (new, _))| format!("[{i},{new}]")));
        self.last_sent = raw;
        let clean = M::from_image(&self.golden.raw()).raw();
        let pairs = clean.iter().zip(&self.last_sent).enumerate();
        self.damaged = pairs.filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
        let hits = json::list(std::mem::take(&mut self.fresh_hits));
        let replaced = std::mem::take(&mut self.replaced);
        // The text rarely changes, so it is sent only when it does.
        let shown = if self.shown == self.shown_sent {
            "null".into()
        } else {
            self.shown_sent = self.shown.clone();
            self.shown.json()
        };
        format!(
            "{{\"changes\":{changes},\"hit\":{hits},\"replaced\":{replaced},\"shown\":{shown},{}}}",
            self.status()
        )
    }

    fn status(&self) -> String {
        let (health, cause) = match &self.health {
            Health::Fine => ("fine", self.last_cause.as_str()),
            Health::Lying => ("lying", self.last_cause.as_str()),
            Health::Stopped(cause) => ("stopped", cause.as_str()),
        };
        format!(
            "\"damaged\":{},\"health\":\"{health}\",\"cause\":{},\"hits\":{},\"answered\":{},\"broken\":{}",
            json::list(&self.damaged),
            json::bytes(cause.as_bytes()),
            self.hits,
            self.answered,
            self.broken,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sts_core::Mirrored;
    use sts_core::host::get;

    #[test]
    fn plain_breaks_shows_it_and_comes_back() {
        let mut rng = Rng::new(1);
        let mut c = Contestant::<Plain>::new("x");
        let mut rounds = 0;
        while c.health == Health::Fine {
            c.shoot(&mut rng);
            c.ask(&get("/"), true);
            c.settle();
            rounds += 1;
            assert!(rounds < 1000, "plain memory should not last");
        }
        assert_eq!(c.broken, 1);
        for _ in 0..SHOW_LYING {
            c.settle();
        }
        assert_eq!(c.health, Health::Fine);
        assert!(c.update().contains("\"replaced\":true"));
        assert!(matches!(c.ask(&get("/"), true), Some(Ok(_))));
        assert!(c.update().contains("Still here"));
        assert!(c.update().contains("\"shown\":null"), "unchanged text is not sent again");
    }

    #[test]
    fn mirrored_takes_its_share_of_hits_and_stays_fine() {
        let mut rng = Rng::new(1);
        let mut c = Contestant::<Mirrored>::new("x");
        for _ in 0..4_000 {
            c.shoot(&mut rng);
            assert!(matches!(c.ask(&get("/visits"), true), Some(Ok(_))));
            c.settle();
        }
        assert!((9_800..10_200).contains(&c.hits), "2.5 hits a shot, got {}", c.hits);
        assert_eq!((c.broken, c.answered), (0, 4_000));
        c.update();
        assert!(c.status().contains("\"damaged\":[]"));
    }

    #[test]
    fn a_page_that_joins_between_updates_sees_no_false_damage() {
        let mut c = Contestant::<Mirrored>::new("x");
        c.update();
        c.ask(&get("/visits"), true);
        assert!(c.snapshot().contains("\"damaged\":[]"));
        c.memory.flip(9 * 8);
        assert!(c.update().contains("\"damaged\":[9]"));
        assert!(c.snapshot().contains("\"damaged\":[9]"));
    }

    #[test]
    fn the_layout_covers_every_byte() {
        let layout = Contestant::<Mirrored>::new("x").layout();
        assert_eq!(layout.matches("check").count(), 2);
        let total: usize = layout
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse::<usize>().ok())
            .sum();
        assert_eq!(total, SITE.image.len() * 5 / 2);
    }
}
