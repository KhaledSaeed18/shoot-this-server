//! Steady fire. Shots arrive at random while the server works, and a repair
//! pass runs after every request. The question is how many requests it answers
//! before something breaks.
//!
//! Fire is measured per area, like real radiation: a memory that is three times
//! bigger takes three times more hits.

use crate::stats::{in_parallel, mean, poisson, trial_rng};
use crate::traffic::requests;
use sts_core::site::SITE;
use sts_core::{Memory, Mirrored, Outcome, Plain, Rng, Secded, Voted, serve};

const MAX_ROUNDS: u64 = 5_000_000;
/// Rows predicted to last longer than this are not run.
const PATIENCE: f64 = 100_000.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    /// A client got a wrong answer and nobody noticed.
    Lied,
    /// It stopped: a crash, a hang, or damage it knew it could not repair.
    Stopped,
}

struct Siege {
    /// Requests until the program's own view of its memory was first wrong.
    to_damage: u64,
    /// Requests until a client could notice.
    to_failure: u64,
    end: End,
}

fn siege<M: Memory>(shots_per_round: f64, mut rng: Rng, requests: &[Vec<u8>]) -> Siege {
    let mut m = M::from_image(&SITE.image);
    let mut golden = Plain::from_image(&SITE.image);
    let mut damage = None;
    for round in 0..MAX_ROUNDS {
        for _ in 0..poisson(&mut rng, shots_per_round) {
            m.flip(rng.below(m.raw_bits() as u64) as usize);
        }
        let request = &requests[round as usize % requests.len()];
        let expected = serve(&mut golden, request);
        let outcome = serve(&mut m, request);
        let failed = |end| Siege { to_damage: damage.unwrap_or(round), to_failure: round, end };
        if outcome != expected {
            let lied = matches!(outcome, Outcome::Reply(_));
            return failed(if lied { End::Lied } else { End::Stopped });
        }
        let Ok(image) = m.scrub().and_then(|()| m.image()) else {
            return failed(End::Stopped);
        };
        if damage.is_none() && image != golden.raw() {
            damage = Some(round);
        }
    }
    panic!("still standing after {MAX_ROUNDS} requests; raise the fire or the limit");
}

/// Expected requests until a repair pass can no longer undo the damage, when
/// `hits` is the average number of hits per bit in one round. These count the
/// smallest fatal combination only.
mod theory {
    use sts_core::memory::ecc::TRIPLE_FLIPS_THAT_FOOL_IT;

    /// Two hits in one word of 32 data bits and 8 check bits.
    pub fn secded(words: f64, hits: f64) -> f64 {
        1.0 / (words * (40.0 * hits).powi(2) / 2.0)
    }

    /// The same bit hit in two of three copies.
    pub fn voted(words: f64, hits: f64) -> f64 {
        1.0 / (words * 32.0 * 3.0 * hits.powi(2))
    }

    /// Two hits in each copy of a word, or three in one copy that look like a
    /// single flip plus one in the other.
    pub fn mirrored(words: f64, hits: f64) -> f64 {
        let word = 40.0 * hits;
        1.0 / (words * word.powi(4) * (1.0 / 4.0 + 2.0 * TRIPLE_FLIPS_THAT_FOOL_IT / 6.0))
    }
}

fn row<M: Memory>(density: f64, seed: u64, trials: u64, theory: fn(f64, f64) -> f64) {
    let requests = requests();
    let bits = SITE.image.len() as f64 * 8.0;
    let predicted = theory(bits / 32.0, density / bits);
    let shots_per_round = density * M::from_image(&SITE.image).raw_bits() as f64 / bits;
    print!("| {} | {density} | {shots_per_round:.2} |", M::NAME);
    if predicted > PATIENCE {
        println!(" {predicted:.0} | not run | not run | - | - |");
        return;
    }
    let runs = in_parallel(trials, |i| siege::<M>(shots_per_round, trial_rng(seed, i), &requests));
    let average = |pick: fn(&Siege) -> u64| {
        let (mean, range) = mean(&runs.iter().map(|r| pick(r) as f64).collect::<Vec<_>>());
        let digits = if mean < 100.0 { 1 } else { 0 };
        format!("{mean:.digits$} ± {range:.digits$}")
    };
    let share = |end| 100.0 * runs.iter().filter(|r| r.end == end).count() as f64 / trials as f64;
    println!(
        " {} | {} | {} | {:.0}% | {:.0}% |",
        if predicted > 0.0 { format!("{predicted:.0}") } else { "-".into() },
        average(|r| r.to_damage),
        average(|r| r.to_failure),
        share(End::Lied),
        share(End::Stopped),
    );
}

pub fn report(seed: u64, trials: u64) {
    println!(
        "{trials} sieges per row, seed {seed}. One request, then one repair pass, per round.\n\
         Fire is the average number of hits per round on every {} bytes.\n",
        SITE.image.len()
    );
    println!(
        "| memory | fire | hits per round | predicted requests to damage | requests to damage | requests to failure | lied | stopped |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for density in [1.0, 4.0, 8.0] {
        row::<Plain>(density, seed, trials, |_, _| 0.0);
        row::<Secded>(density, seed, trials, theory::secded);
        row::<Voted>(density, seed, trials, theory::voted);
        row::<Mirrored>(density, seed, trials, theory::mirrored);
    }
}
