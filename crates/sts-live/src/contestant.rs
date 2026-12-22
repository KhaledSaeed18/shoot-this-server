//! One server on the range, with an unshot twin that says what the right answer
//! would have been.

use crate::json;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;
use sts_core::site::SITE;
use sts_core::{Memory, Outcome, Plain, Rng, serve};
use sts_crew::{
    Cause, Crew, Gone, Launcher, Lost, Part, Replaced, Report, Server, Shooter, Target,
};

/// Rounds a broken server stays on show before a fresh one takes its place.
const SHOW_STOPPED: u32 = 200;
const SHOW_LYING: u32 = 500;
/// Bits flipped in a process to wreck it. Nearly always fatal.
pub const WRECK: u32 = 10_000;
/// How much later than a wrong reply the news may come that the server lost its
/// memory, which explains it.
const NEWS: Duration = Duration::from_millis(50);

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
    fn new(request: &[u8], reply: &[u8], expected: &[u8]) -> Self {
        let path = request.split(|&b| b == b' ').nth(1).unwrap_or_default();
        Shown { path: path.into(), reply: reply.into(), expected: expected.into() }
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

/// What the pages know about one engine.
struct View {
    /// The stored bytes, and which of them were damaged, at the last update.
    /// Both are kept because a page may join between two updates.
    bytes: Vec<u8>,
    damaged: Vec<usize>,
    /// Since the last update.
    hits: Vec<usize>,
    replaced: Option<Replaced>,
}

/// What runs the server.
enum Host {
    /// One engine, whose answers nobody checks.
    Bare(Box<Crew>),
    /// Three engines and a supervisor, all of which can be hit.
    Guarded(Server),
}

impl Host {
    fn start(guarded: bool, program: &Path, memory: &str) -> io::Result<Self> {
        if guarded {
            let port = TcpListener::bind("127.0.0.1:0")?;
            return Ok(Host::Guarded(Server::start(program, memory, port)?));
        }
        let crew = Crew::new(Launcher {
            program: program.into(),
            memory: memory.into(),
            image: SITE.image.clone(),
            engines: 1,
            // An engine that hangs keeps everyone waiting this long.
            patience: Duration::from_millis(500),
        })?;
        Ok(Host::Bare(Box::new(crew)))
    }

    fn shooter(&self) -> Shooter {
        match self {
            Host::Bare(crew) => crew.shooter(),
            Host::Guarded(server) => server.shooter(),
        }
    }
}

pub struct Contestant<M> {
    label: &'static str,
    program: PathBuf,
    host: Host,
    shooter: Shooter,
    /// Never runs; it only knows how this kind of memory is laid out.
    model: M,
    golden: Plain,
    health: Health,
    /// Whether the engines can still be asked what they store.
    readable: bool,
    rounds_broken: u32,
    /// Hits, rebuilt engines and replaced supervisors since this copy started; the
    /// rest is since opening time.
    hits: u64,
    rebuilt: u64,
    supervisors: u64,
    /// How long the last replacement took, until the pages have been told.
    supervisor: Option<Duration>,
    answered: u64,
    broken: u64,
    last_cause: String,
    shown: Shown,
    /// What the pages were last told to show.
    shown_sent: Shown,
    /// Whether a fresh copy took over since the last update.
    fresh: bool,
    views: Vec<View>,
}

impl<M: Memory> Contestant<M> {
    /// A server without any protection around it.
    pub fn bare(label: &'static str, program: &Path) -> io::Result<Self> {
        Self::new(label, false, program)
    }

    /// A server with everything this project has to offer.
    pub fn guarded(label: &'static str, program: &Path) -> io::Result<Self> {
        Self::new(label, true, program)
    }

    fn new(label: &'static str, guarded: bool, program: &Path) -> io::Result<Self> {
        let model = M::from_image(&SITE.image);
        let view =
            || View { bytes: model.raw(), damaged: Vec::new(), hits: Vec::new(), replaced: None };
        let engines = if guarded { Server::ENGINES } else { 1 };
        let host = Host::start(guarded, program, M::NAME)?;
        Ok(Contestant {
            label,
            program: program.into(),
            shooter: host.shooter(),
            host,
            views: (0..engines).map(|_| view()).collect(),
            model,
            golden: Plain::from_image(&SITE.image),
            health: Health::Fine,
            readable: true,
            rounds_broken: 0,
            hits: 0,
            rebuilt: 0,
            supervisors: 0,
            supervisor: None,
            answered: 0,
            broken: 0,
            last_cause: String::new(),
            shown: Shown::default(),
            shown_sent: Shown::default(),
            fresh: false,
        })
    }

    pub fn health(&self) -> &Health {
        &self.health
    }

    /// One shot covers the same area on every server, so a bigger one takes
    /// proportionally more hits. A fraction becomes a chance of one more.
    pub fn shoot(&mut self, rng: &mut Rng) {
        let each = self.model.raw_bits() as u64;
        let (bits, area) = (each * self.views.len() as u64, SITE.image.len() as u64 * 8);
        let hits = bits / area + u64::from(rng.below(area) < bits % area);
        for _ in 0..hits {
            let place = rng.below(bits);
            self.hit((place / each) as usize, (place % each) as u32);
        }
    }

    pub fn hit(&mut self, engine: usize, bit: u32) {
        self.shooter.flip(engine, &[bit]);
        self.views[engine].hits.push(bit as usize / 8);
        self.hits += 1;
    }

    /// Ruins the whole process of one random engine while it works.
    pub fn wreck(&mut self, rng: &mut Rng) {
        let engine = rng.below(self.views.len() as u64) as usize;
        self.ruin(Target::Engine(engine), rng);
    }

    /// Ruins the supervisor, if there is one.
    pub fn wreck_supervisor(&mut self, rng: &mut Rng) {
        if matches!(self.host, Host::Guarded(_)) {
            self.ruin(Target::Supervisor, rng);
        }
    }

    fn ruin(&mut self, target: Target, rng: &mut Rng) {
        if !matches!(self.health, Health::Stopped(_)) {
            self.shooter.aim(target);
            self.shooter.fire(target, Part::All, rng.next_u64(), WRECK);
        }
    }

    /// Asks one question and checks the answer. `None` if the server is down.
    ///
    /// Only the range's own questions are put on show. A visitor's text must not
    /// appear on everyone else's page.
    pub fn ask(&mut self, request: &[u8], show: bool) -> Option<Result<Vec<u8>, ()>> {
        if matches!(self.health, Health::Stopped(_)) {
            return None;
        }
        // The same for everyone, or the twin would remember something else.
        let request = &Server::question(request);
        let Outcome::Reply(expected) = serve(&mut self.golden, request) else {
            unreachable!("the unshot twin always answers")
        };
        let reply = match &mut self.host {
            Host::Bare(crew) => crew.ask(request).map_err(|lost| match lost {
                Lost::Stopped(reason) => format!("It {reason}."),
                Lost::NoMajority => {
                    self.readable = false;
                    "Its only engine was destroyed.".into()
                }
            }),
            Host::Guarded(server) => {
                server.ask(request).map_err(|Gone| "Nothing answers any more.".into())
            }
        };
        let right = reply.as_ref() == Ok(&expected);
        if !right && matches!(self.host, Host::Guarded(_)) {
            std::thread::sleep(NEWS);
        }
        let reply = match reply {
            _ if self.hear() => Err("All of its engines broke at the same moment.".into()),
            reply => reply,
        };
        let reply = match reply {
            Ok(reply) => reply,
            Err(why) => {
                if show {
                    self.shown = Shown::new(request, &[], &expected);
                }
                if matches!(self.host, Host::Guarded(_)) {
                    self.readable = false;
                }
                self.fail(Health::Stopped(why));
                return None;
            }
        };
        if show && !(right && self.health == Health::Lying) {
            self.shown = Shown::new(request, &reply, &expected);
        }
        if !right {
            self.fail(Health::Lying);
            return Some(Err(()));
        }
        self.answered += 1;
        Some(Ok(reply))
    }

    /// Notes what was replaced. True if the server lost its memory.
    fn hear(&mut self) -> bool {
        let Host::Guarded(server) = &mut self.host else { return false };
        let mut forgot = false;
        for report in server.reports() {
            match report {
                Report::New => forgot = true,
                Report::Restarted(took) => {
                    self.supervisors += 1;
                    self.supervisor = Some(took);
                }
                Report::Replaced(r) if r.cause == Cause::Renewed => {}
                Report::Replaced(r) => {
                    self.rebuilt += 1;
                    self.views[r.engine].replaced = Some(r);
                }
            }
        }
        forgot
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

    /// The end of a round: replaces a server that broke a while ago.
    pub fn settle(&mut self) {
        let patience = match self.health {
            Health::Fine => return,
            Health::Lying => SHOW_LYING,
            Health::Stopped(_) => SHOW_STOPPED,
        };
        self.rounds_broken += 1;
        // If it does not start, the next round tries again.
        if self.rounds_broken >= patience && self.start_over().is_ok() {
            self.shooter = self.host.shooter();
            self.golden = Plain::from_image(&SITE.image);
            self.health = Health::Fine;
            self.readable = true;
            self.hits = 0;
            self.rebuilt = 0;
            self.supervisors = 0;
            self.fresh = true;
        }
    }

    fn start_over(&mut self) -> io::Result<()> {
        match &mut self.host {
            Host::Bare(crew) => crew.start_over(),
            host @ Host::Guarded(_) => {
                *host = Host::start(true, &self.program, M::NAME)?;
                Ok(())
            }
        }
    }

    /// What never changes: how each engine's stored bytes are laid out, as runs
    /// of `[region, length]`.
    pub fn layout(&self) -> String {
        let mut runs: Vec<(&str, usize)> = Vec::new();
        for byte in 0..self.model.raw_bits() / 8 {
            let kind = if self.model.is_check(byte * 8) {
                "check"
            } else {
                SITE.region_of(self.model.locate(byte * 8))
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
        let engines = self.views.iter().map(|v| {
            format!("{{\"bytes\":{},\"damaged\":{}}}", json::list(&v.bytes), json::list(&v.damaged))
        });
        format!(
            "{{\"label\":\"{}\",\"layout\":{},\"engines\":{},\"shown\":{},{}}}",
            self.label,
            self.layout(),
            json::list(engines),
            self.shown_sent.json(),
            self.status(),
        )
    }

    /// What changed since the last update.
    pub fn update(&mut self) -> String {
        let clean = M::from_image(&self.golden.raw()).raw();
        let mut engines = Vec::new();
        for (i, view) in self.views.iter_mut().enumerate() {
            let mut changes = Vec::new();
            let raw = if self.readable { self.shooter.raw(i) } else { None };
            // A wrecked engine may say anything, or nothing.
            if let Some(raw) = raw.filter(|raw| raw.len() == clean.len()) {
                let pairs = raw.iter().zip(&view.bytes).enumerate();
                changes.extend(
                    pairs.filter(|(_, (a, b))| a != b).map(|(i, (a, _))| format!("[{i},{a}]")),
                );
                let pairs = clean.iter().zip(&raw).enumerate();
                view.damaged = pairs.filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
                view.bytes = raw;
            }
            let replaced = view.replaced.take().map_or("null".into(), |r| {
                format!("[\"{}\",{:.1}]", name(r.cause), r.took.as_secs_f64() * 1e3)
            });
            engines.push(format!(
                "{{\"changes\":{},\"hit\":{},\"damaged\":{},\"replaced\":{replaced}}}",
                json::list(changes),
                json::list(std::mem::take(&mut view.hits)),
                json::list(&view.damaged),
            ));
        }
        let fresh = std::mem::take(&mut self.fresh);
        // The text rarely changes, so it is sent only when it does.
        let shown = if self.shown == self.shown_sent {
            "null".into()
        } else {
            self.shown_sent = self.shown.clone();
            self.shown.json()
        };
        let supervisor = self
            .supervisor
            .take()
            .map_or("null".into(), |t| format!("{:.1}", t.as_secs_f64() * 1e3));
        format!(
            "{{\"engines\":{},\"supervisor\":{supervisor},\"fresh\":{fresh},\"shown\":{shown},{}}}",
            json::list(engines),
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
            "\"health\":\"{health}\",\"cause\":{},\"hits\":{},\"rebuilt\":{},\"supervisors\":{},\"answered\":{},\"broken\":{}",
            json::bytes(cause.as_bytes()),
            self.hits,
            self.rebuilt,
            self.supervisors,
            self.answered,
            self.broken,
        )
    }
}

fn name(cause: Cause) -> &'static str {
    match cause {
        Cause::Outvoted => "outvoted",
        Cause::GaveUp => "gave up",
        Cause::Died => "died",
        Cause::Silent => "silent",
        Cause::Renewed => "renewed",
        Cause::Rewound => "rewound",
    }
}
