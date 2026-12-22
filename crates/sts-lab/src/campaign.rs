//! One flip per run. Each run starts from a fresh server, plays the same twenty
//! requests, takes one hit, and is compared with a run that took none.

use crate::stats::{in_parallel, trial_rng, wilson};
use crate::traffic::requests;
use std::collections::BTreeMap;
use sts_core::host::Exchange;
use sts_core::site::SITE;
use sts_core::{Memory, Mirrored, Outcome, Plain, Rng, Secded, Voted, serve};

/// What one hit did. The first thing a client could notice decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fate {
    NoEffect,
    /// Every reply was right, but the memory ended up different.
    Hidden,
    /// A wrong reply was sent as if nothing had happened. The worst case.
    WrongReply,
    Crash,
    Hang,
}

const FATES: [Fate; 5] = [Fate::NoEffect, Fate::Hidden, Fate::WrongReply, Fate::Crash, Fate::Hang];

/// When the hit lands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Between two random instructions, so always in the middle of work.
    Busy,
    /// While the server waits for a request, which is most of a real server's day.
    Idle,
}

/// The run without a hit that all others are compared with.
struct Clean {
    requests: Vec<Vec<u8>>,
    replies: Vec<Outcome>,
    steps: u64,
    image: Vec<u8>,
}

impl Clean {
    fn new<M: Memory>() -> Self {
        let mut m = M::from_image(&SITE.image);
        let requests = requests();
        let mut steps = 0;
        let mut replies = Vec::new();
        for request in &requests {
            let mut exchange = Exchange::new(request);
            replies.push(exchange.finish(&mut m));
            steps += exchange.steps();
        }
        assert!(replies.iter().all(|r| matches!(r, Outcome::Reply(_))));
        Clean { requests, replies, steps, image: m.image().expect("no hits, no damage") }
    }
}

struct Shot {
    region: &'static str,
    fate: Fate,
}

fn trial<M: Memory>(fresh: &M, clean: &Clean, when: When, mut rng: Rng) -> Shot {
    let mut m = fresh.clone();
    let bit = rng.below(m.raw_bits() as u64) as usize;
    let region = SITE.region_of(m.locate(bit));
    let fate = match when {
        When::Busy => hit_while_busy(&mut m, clean, bit, rng.below(clean.steps)),
        When::Idle => {
            let before = rng.below(clean.requests.len() as u64) as usize;
            hit_while_idle(&mut m, clean, bit, before)
        }
    };
    Shot { region, fate }
}

/// Plays all requests, with the hit just before instruction number `moment`.
fn hit_while_busy<M: Memory>(m: &mut M, clean: &Clean, bit: usize, moment: u64) -> Fate {
    let mut done = 0;
    let mut loaded = true;
    for (request, expected) in clean.requests.iter().zip(&clean.replies) {
        let mut exchange = Exchange::new(request);
        let mut outcome = None;
        if loaded {
            outcome = exchange.run(m, moment - done);
            if outcome.is_none() {
                m.flip(bit);
                loaded = false;
            }
        }
        let outcome = outcome.unwrap_or_else(|| exchange.finish(m));
        done += exchange.steps();
        if let Some(fate) = judge(&outcome, expected) {
            return fate;
        }
    }
    settle(m, clean)
}

/// Plays all requests, with the hit just before request number `before`.
fn hit_while_idle<M: Memory>(m: &mut M, clean: &Clean, bit: usize, before: usize) -> Fate {
    for (i, (request, expected)) in clean.requests.iter().zip(&clean.replies).enumerate() {
        if i == before {
            m.flip(bit);
        }
        if let Some(fate) = judge(&serve(m, request), expected) {
            return fate;
        }
    }
    settle(m, clean)
}

fn judge(outcome: &Outcome, expected: &Outcome) -> Option<Fate> {
    match outcome {
        o if o == expected => None,
        Outcome::Reply(_) => Some(Fate::WrongReply),
        Outcome::Crash(_) => Some(Fate::Crash),
        Outcome::Hang => Some(Fate::Hang),
    }
}

/// After the last reply: repair what can be repaired and look for leftovers.
fn settle<M: Memory>(m: &mut M, clean: &Clean) -> Fate {
    match m.scrub().and_then(|()| m.image()) {
        Err(_) => Fate::Crash,
        Ok(image) if image == clean.image => Fate::NoEffect,
        Ok(_) => Fate::Hidden,
    }
}

fn count(shots: &[Shot], fate: Fate) -> u64 {
    shots.iter().filter(|s| s.fate == fate).count() as u64
}

fn failures(shots: &[Shot]) -> u64 {
    shots.iter().filter(|s| s.fate >= Fate::WrongReply).count() as u64
}

fn fire<M: Memory>(seed: u64, trials: u64, when: When) -> Vec<Shot> {
    let clean = Clean::new::<M>();
    let fresh = M::from_image(&SITE.image);
    in_parallel(trials, |i| trial(&fresh, &clean, when, trial_rng(seed, i)))
}

fn row<M: Memory>(seed: u64, trials: u64, when: When) -> Vec<Shot> {
    let shots = fire::<M>(seed, trials, when);
    let bits = M::from_image(&SITE.image).raw_bits();
    let (low, high) = wilson(failures(&shots), trials);
    print!("| {} | {bits} |", M::NAME);
    for fate in FATES {
        print!(" {} |", count(&shots, fate));
    }
    println!(
        " {:.2}% ({:.2} to {:.2}) |",
        100.0 * failures(&shots) as f64 / trials as f64,
        100.0 * low,
        100.0 * high
    );
    shots
}

pub fn report(seed: u64, trials: u64) {
    let clean = Clean::new::<Plain>();
    println!(
        "{trials} runs per row, seed {seed}. Each run: {} requests, {} instructions, one flip.\n",
        clean.requests.len(),
        clean.steps
    );
    for (when, title) in [(When::Busy, "Hit while working"), (When::Idle, "Hit while waiting")] {
        println!("**{title}**\n");
        println!(
            "| memory | bits | no effect | hidden | wrong reply | crash | hang | failed (95% range) |"
        );
        println!("|---|---|---|---|---|---|---|---|");
        let plain = row::<Plain>(seed, trials, when);
        row::<Secded>(seed, trials, when);
        row::<Voted>(seed, trials, when);
        row::<Mirrored>(seed, trials, when);
        println!("\nWhere the plain server was hit:\n");
        println!("| region | hits | no effect | hidden | wrong reply | crash | hang | failed |");
        println!("|---|---|---|---|---|---|---|---|");
        let mut regions = BTreeMap::<usize, Vec<Shot>>::new();
        for shot in plain {
            let place = SITE.regions.iter().position(|r| r.name == shot.region);
            regions.entry(place.unwrap_or(usize::MAX)).or_default().push(shot);
        }
        for shots in regions.values() {
            print!("| {} | {} |", shots[0].region, shots.len());
            for fate in FATES {
                print!(" {} |", count(shots, fate));
            }
            println!(" {:.0}% |", 100.0 * failures(shots) as f64 / shots.len() as f64);
        }
        println!();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_flip_never_beats_the_protected_servers() {
        for when in [When::Busy, When::Idle] {
            for shots in [
                fire::<Voted>(7, 2_000, when),
                fire::<Secded>(7, 2_000, when),
                fire::<Mirrored>(7, 2_000, when),
            ] {
                assert_eq!(count(&shots, Fate::NoEffect), 2_000);
            }
        }
    }

    #[test]
    fn the_plain_server_does_get_hurt_and_repeats_exactly() {
        let fates = |seed| -> Vec<Fate> {
            fire::<Plain>(seed, 2_000, When::Busy).iter().map(|s| s.fate).collect()
        };
        let first = fates(7);
        assert_eq!(first, fates(7));
        assert_ne!(first, fates(8));
        for fate in FATES {
            assert!(first.contains(&fate), "never saw {fate:?}");
        }
    }

    /// A shot at the seam between two requests must still be fired exactly once.
    #[test]
    fn every_moment_fires_exactly_once() {
        let clean = Clean::new::<Plain>();
        let fresh = Plain::from_image(&SITE.image);
        // Nothing reads or writes the padding, so a hit there must stay visible.
        let bit = fresh.raw_bits() - 1;
        for moment in 0..clean.steps {
            let fate = hit_while_busy(&mut fresh.clone(), &clean, bit, moment);
            assert_eq!(fate, Fate::Hidden, "moment {moment}");
        }
    }

    #[test]
    fn all_memories_run_the_same_instructions() {
        let steps = Clean::new::<Plain>().steps;
        assert_eq!(steps, Clean::new::<Voted>().steps);
        assert_eq!(steps, Clean::new::<Secded>().steps);
        assert_eq!(steps, Clean::new::<Mirrored>().steps);
    }
}
