//! Destroys real engine processes while they work, and compares every reply with
//! a server that is never hurt.
//!
//! Shots are seeded, but where a process keeps things in memory is up to the
//! operating system, so counts differ a little from run to run.

use crate::stats::{trial_rng, wilson};
use crate::traffic::requests;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use sts_core::site::SITE;
use sts_core::{Memory, Mirrored, Outcome, Plain, serve};
use sts_crew::{Cause, Crew, Launcher, Part, Shooter, Target};

/// Bits flipped in one engine's process. It has about seven million that matter.
pub const SIZES: [u32; 5] = [1, 10, 100, 1_000, 10_000];
/// What the live range does: one wreck and one planned renewal every 50 requests.
pub const LIVE_FLIPS: u32 = 10_000;
pub const LIVE_REQUESTS: usize = 50;

fn crew(memory: &'static str, engines: usize) -> Crew {
    let launcher = Launcher {
        program: std::env::current_exe().expect("this program has a path"),
        memory: memory.into(),
        image: SITE.image.clone(),
        engines,
        // Alone, a silent engine can only be waited for, so do not wait long.
        patience: if engines == 1 { Duration::from_millis(500) } else { Duration::from_secs(5) },
    };
    Crew::new(launcher).expect("engines start")
}

/// A crew, its unhurt twin, and what has happened to them.
struct Fight {
    crew: Crew,
    shooter: Shooter,
    golden: Plain,
    asked: usize,
    wrong: u64,
    lost: u64,
}

impl Fight {
    fn new(memory: &'static str, engines: usize) -> Self {
        let golden = Plain::from_image(&SITE.image);
        let crew = crew(memory, engines);
        Fight { shooter: crew.shooter(), crew, golden, asked: 0, wrong: 0, lost: 0 }
    }

    /// One request, compared with the right answer. False if the server is gone,
    /// in which case a new one has taken over.
    fn ask(&mut self, traffic: &[Vec<u8>], during: impl FnOnce(&mut Shooter)) -> bool {
        let request = &traffic[self.asked % traffic.len()];
        self.asked += 1;
        let Outcome::Reply(right) = serve(&mut self.golden, request) else {
            unreachable!("the unhurt server always answers")
        };
        let reply = self.crew.ask_once(0, request, || during(&mut self.shooter));
        if let Ok(reply) = &reply {
            self.wrong += u64::from(*reply != right);
        }
        if reply.is_err() || self.crew.heal().is_err() {
            self.start_over();
            return false;
        }
        true
    }

    fn start_over(&mut self) {
        self.lost += 1;
        self.crew.start_over().expect("engines start");
        self.crew.take_replaced();
        self.golden = Plain::from_image(&SITE.image);
    }
}

#[derive(Default)]
struct Tally {
    trials: u64,
    causes: BTreeMap<Cause, u64>,
    bystanders: u64,
    wrong: u64,
    lost: u64,
    requests: u64,
    rebuilds: Vec<Duration>,
}

/// Three is enough to finish quickly without taking over the computer: every
/// fight already keeps up to three engines busy.
pub fn at_once<T: Send>(jobs: u64, job: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let workers = 3.min(jobs);
    let results = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for w in 0..workers {
            let (job, results) = (&job, &results);
            scope.spawn(move || {
                let result = job(w);
                results.lock().expect("no worker panicked").push(result);
            });
        }
    });
    results.into_inner().expect("no worker panicked")
}

fn sum(parts: Vec<Tally>) -> Tally {
    let mut all = Tally::default();
    for part in parts {
        all.trials += part.trials;
        all.bystanders += part.bystanders;
        all.wrong += part.wrong;
        all.lost += part.lost;
        all.requests += part.requests;
        all.rebuilds.extend(part.rebuilds);
        for (cause, n) in part.causes {
            *all.causes.entry(cause).or_default() += n;
        }
    }
    all
}

/// Hits one engine once, at a random moment of a request, and watches what
/// becomes of it over the next requests.
fn single(seed: u64, trials: u64, part: Part, flips: u32) -> Tally {
    let traffic = requests();
    sum(at_once(trials, |worker| {
        let mut fight = Fight::new(Mirrored::NAME, 3);
        let mut tally = Tally::default();
        for trial in (worker..trials).step_by(3) {
            let mut rng = trial_rng(seed ^ u64::from(flips) << 32 ^ (part as u64) << 60, trial);
            let victim = rng.below(3) as usize;
            let target = Target::Engine(victim);
            let (delay, shot) = (Duration::from_micros(rng.below(200)), rng.next_u64());
            fight.shooter.aim(target);
            let mut alive = fight.ask(&traffic, |shooter| {
                std::thread::sleep(delay);
                shooter.fire(target, part, shot, flips);
            });
            tally.requests += 1;
            for _ in 1..traffic.len() {
                alive = alive && fight.ask(&traffic, |_| {});
                tally.requests += 1;
            }
            let replaced = fight.crew.take_replaced();
            let hurt = replaced.iter().find(|r| r.engine == victim);
            match hurt {
                Some(r) => {
                    *tally.causes.entry(r.cause).or_default() += 1;
                    tally.rebuilds.push(r.took);
                }
                // Clear away damage that did not show, so that trials stay apart.
                None if alive && fight.crew.renew(victim).is_err() => fight.start_over(),
                None => {}
            }
            tally.bystanders += replaced.iter().filter(|r| r.engine != victim).count() as u64;
            fight.crew.take_replaced();
            tally.trials += 1;
        }
        (tally.wrong, tally.lost) = (fight.wrong, fight.lost);
        tally
    }))
}

/// The conditions of the live range, for as many wrecks as asked: hidden damage
/// may pile up until the engine's turn to be renewed comes.
fn storm(seed: u64, wrecks: u64, memory: &'static str, engines: usize) -> Tally {
    let traffic = requests();
    sum(at_once(wrecks, |worker| {
        let mut fight = Fight::new(memory, engines);
        let mut tally = Tally::default();
        for wreck in (worker..wrecks).step_by(3) {
            let mut rng = trial_rng(!seed, wreck);
            let (victim, shot) = (rng.below(engines as u64) as usize, rng.next_u64());
            let hit_at = rng.below(LIVE_REQUESTS as u64) as usize;
            for i in 0..LIVE_REQUESTS {
                if i == hit_at {
                    let target = Target::Engine(victim);
                    fight.shooter.aim(target);
                    fight.ask(&traffic, |s| s.fire(target, Part::All, shot, LIVE_FLIPS));
                } else {
                    fight.ask(&traffic, |_| {});
                }
                tally.requests += 1;
            }
            // A crew of one has nobody to renew it.
            if engines > 1 && fight.crew.renew((wreck / 3 % engines as u64) as usize).is_err() {
                fight.start_over();
            }
            for r in fight.crew.take_replaced() {
                *tally.causes.entry(r.cause).or_default() += 1;
                tally.rebuilds.push(r.took);
            }
            tally.trials += 1;
        }
        (tally.wrong, tally.lost) = (fight.wrong, fight.lost);
        tally
    }))
}

/// Returns how long the rebuilds took, and how much went wrong.
fn singles(seed: u64, trials: u64, part: Part) -> (Vec<Duration>, u64) {
    let of = |tally: &Tally, cause| *tally.causes.get(&cause).unwrap_or(&0);
    println!(
        "| bits flipped | trials | engine still fine | outvoted | gave up | died | silent | \
         wrong replies | server lost |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    let (mut rebuilds, mut failures) = (Vec::new(), 0);
    for flips in SIZES {
        let t = single(seed, trials / SIZES.len() as u64, part, flips);
        let hurt: u64 = t.causes.values().sum();
        println!(
            "| {flips} | {} | {:.1}% | {} | {} | {} | {} | {} of {} | {} |",
            t.trials,
            (t.trials - hurt) as f64 / t.trials as f64 * 100.0,
            of(&t, Cause::Outvoted),
            of(&t, Cause::GaveUp),
            of(&t, Cause::Died),
            of(&t, Cause::Silent),
            t.wrong,
            t.requests,
            t.lost,
        );
        if t.bystanders > 0 {
            eprintln!("{} unhurt engines were too slow and were replaced too", t.bystanders);
        }
        failures += t.wrong + t.lost;
        rebuilds.extend(t.rebuilds);
    }
    (rebuilds, failures)
}

/// Returns how many wrong replies and lost servers there were with three engines. Fewer
/// are expected to fail.
pub fn report(seed: u64, trials: u64) -> u64 {
    println!("One engine of three is hit once, then 20 requests follow.\n");
    println!("**Hit in its data**\n");
    let (mut rebuilds, mut failures) = singles(seed, trials, Part::Data);
    if Part::PROGRAM_CAN_BE_HIT {
        println!("\n**Hit in its machine code and constants**\n");
        let (more, failed) = singles(seed, trials, Part::Program);
        rebuilds.extend(more);
        failures += failed;
    } else {
        println!("\nThis system does not let machine code be changed; Linux does.");
    }
    rebuilds.sort();
    if let (Some(middle), Some(slow)) =
        (rebuilds.get(rebuilds.len() / 2), rebuilds.get(rebuilds.len() * 99 / 100))
    {
        println!(
            "\nRebuilding an engine: {middle:.1?} typically, {slow:.1?} at worst in 99 of 100."
        );
    }

    println!(
        "\nLive conditions: {LIVE_FLIPS} flips in one engine every {LIVE_REQUESTS} requests.\n"
    );
    println!("| server | wrecks | requests | wrong replies | server lost | lost per wreck, 95% |");
    println!("|---|---|---|---|---|---|");
    for (name, memory, engines, wrecks) in [
        ("one engine, no protection", Plain::NAME, 1, trials / 20),
        ("one engine, repairs itself", Mirrored::NAME, 1, trials / 20),
        ("three engines", Mirrored::NAME, 3, trials),
    ] {
        let start = Instant::now();
        let t = storm(seed, wrecks, memory, engines);
        let (low, high) = wilson(t.lost, t.trials);
        println!(
            "| {name} | {} | {} | {} | {} | {:.2}% to {:.2}% |",
            t.trials,
            t.requests,
            t.wrong,
            t.lost,
            low * 100.0,
            high * 100.0
        );
        eprintln!("{name}: {:.0?}, replaced {:?}", start.elapsed(), t.causes);
        if engines > 1 {
            failures += t.wrong + t.lost;
        }
    }
    failures
}
