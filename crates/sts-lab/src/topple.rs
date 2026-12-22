//! Destroys the supervisor of a server on a real port, and then any of its four
//! processes, and compares every reply with a server that is never hurt.

use crate::stats::{trial_rng, wilson};
use crate::traffic::requests;
use crate::wreck::{LIVE_FLIPS, LIVE_REQUESTS, SIZES, at_once};
use std::net::TcpListener;
use std::time::{Duration, Instant};
use sts_core::site::SITE;
use sts_core::{Memory, Mirrored, Outcome, Plain, serve};
use sts_crew::{Cause, Part, Report, Server, Shooter, Target};

/// How long the news that a server forgot everything may take to get here.
const NEWS: Duration = Duration::from_millis(50);
/// Enough to end a supervisor at once.
const FATAL_FLIPS: u32 = 100_000;
const TAKEOVER_SIZES: [u32; 4] = [30, 100, 300, 1000];
const TAKEOVER_REQUESTS: usize = 6;

fn start_server() -> Server {
    let program = std::env::current_exe().expect("this program has a path");
    let port = TcpListener::bind("127.0.0.1:0").expect("there is a free port");
    Server::start(&program, Mirrored::NAME, port).expect("the server starts")
}

#[derive(Default)]
struct Tally {
    trials: u64,
    requests: u64,
    /// Supervisors that did not end as planned.
    toppled: u64,
    rebuilt: u64,
    wrong: u64,
    /// Servers that lost their memory, or never answered again.
    lost: u64,
    waits: Vec<Duration>,
}

struct Fight {
    server: Server,
    shooter: Shooter,
    golden: Plain,
    traffic: Vec<Vec<u8>>,
    asked: usize,
    tally: Tally,
}

impl Fight {
    fn new() -> Self {
        let server = start_server();
        Fight {
            shooter: server.shooter(),
            server,
            golden: Plain::from_image(&SITE.image),
            traffic: requests(),
            asked: 0,
            tally: Tally::default(),
        }
    }

    /// One request, compared with the right answer.
    fn ask(&mut self, during: impl FnOnce(&mut Shooter) + Send) {
        let request = &self.traffic[self.asked % self.traffic.len()];
        self.asked += 1;
        self.tally.requests += 1;
        let Outcome::Reply(right) = serve(&mut self.golden, request) else {
            unreachable!("the unhurt server always answers")
        };
        let start = Instant::now();
        let reply = std::thread::scope(|scope| {
            scope.spawn(|| during(&mut self.shooter));
            self.server.ask(request)
        });
        self.tally.waits.push(start.elapsed());
        let is_right = reply.as_ref() == Ok(&right);
        if !is_right {
            std::thread::sleep(NEWS);
        }
        let forgot = hear(&mut self.server, &mut self.tally);
        if is_right && !forgot {
            return;
        }
        if forgot || reply.is_err() {
            self.tally.lost += 1;
        } else {
            self.tally.wrong += 1;
        }
        if !forgot {
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            eprintln!("asked {:?}, got {:?}", text(request), reply.map(|r| text(&r)));
        }
        // Keep what happens next apart from this.
        self.server = start_server();
        self.shooter = self.server.shooter();
        self.golden = Plain::from_image(&SITE.image);
    }
}

/// Counts what the server reported. True if it lost its memory.
fn hear(server: &mut Server, tally: &mut Tally) -> bool {
    let mut forgot = false;
    let reports = server.reports();
    if reports.iter().any(|r| matches!(r, Report::New)) {
        eprintln!("lost its memory: {reports:?}");
    }
    for report in reports {
        match report {
            Report::New => forgot = true,
            Report::Restarted(_) => tally.toppled += 1,
            Report::Replaced(r) => tally.rebuilt += u64::from(r.cause != Cause::Renewed),
        }
    }
    forgot
}

fn sum(parts: Vec<Tally>) -> Tally {
    let mut all = Tally::default();
    for part in parts {
        all.trials += part.trials;
        all.requests += part.requests;
        all.toppled += part.toppled;
        all.rebuilt += part.rebuilt;
        all.wrong += part.wrong;
        all.lost += part.lost;
        all.waits.extend(part.waits);
    }
    all.waits.sort_unstable();
    all
}

/// Hits the supervisor once, at a random moment of a request, and asks 20 times.
/// Every trial has a server of its own.
fn single(seed: u64, trials: u64, part: Part, flips: u32) -> Tally {
    sum(at_once(trials, |worker| {
        let mut all = Vec::new();
        for trial in (worker..trials).step_by(3) {
            let mut rng = trial_rng(seed ^ u64::from(flips) << 32 ^ (part as u64) << 60, trial);
            let (delay, shot) = (Duration::from_micros(rng.below(200)), rng.next_u64());
            let mut fight = Fight::new();
            fight.asked = rng.below(fight.traffic.len() as u64) as usize;
            fight.shooter.aim(Target::Supervisor);
            fight.ask(|shooter| {
                std::thread::sleep(delay);
                shooter.fire(Target::Supervisor, part, shot, flips);
            });
            for _ in 1..fight.traffic.len() {
                fight.ask(|_| {});
            }
            fight.tally.trials = 1;
            all.push(fight.tally);
        }
        sum(all)
    }))
}

/// Ends a supervisor, and hits the next one while it looks for the engines and takes
/// over. Then few flips are worse than many, because it may live on with a wrong idea.
fn takeover(seed: u64, trials: u64, flips: u32) -> Tally {
    sum(at_once(trials, |worker| {
        let mut fight = Fight::new();
        for trial in (worker..trials).step_by(3) {
            let mut rng = trial_rng(!seed ^ u64::from(flips) << 32, trial);
            let (first, second) = (rng.next_u64(), rng.next_u64());
            fight.ask(|shooter| {
                shooter.fire(Target::Supervisor, Part::Data, first, FATAL_FLIPS);
                shooter.fire(Target::Supervisor, Part::All, second, flips);
            });
            for _ in 1..TAKEOVER_REQUESTS {
                fight.ask(|_| {});
            }
            fight.tally.trials += 1;
        }
        fight.tally
    }))
}

/// Wrecks a random process of the four, again and again.
fn storm(seed: u64, wrecks: u64) -> Tally {
    sum(at_once(wrecks, |worker| {
        let mut fight = Fight::new();
        for wreck in (worker..wrecks).step_by(3) {
            let mut rng = trial_rng(!seed, wreck);
            let target = match rng.below(Server::ENGINES as u64 + 1) as usize {
                Server::ENGINES => Target::Supervisor,
                engine => Target::Engine(engine),
            };
            let (hit_at, shot) = (rng.below(LIVE_REQUESTS as u64) as usize, rng.next_u64());
            for i in 0..LIVE_REQUESTS {
                if i == hit_at {
                    fight.shooter.aim(target);
                    fight.ask(|shooter| shooter.fire(target, Part::All, shot, LIVE_FLIPS));
                } else {
                    fight.ask(|_| {});
                }
            }
            fight.tally.trials += 1;
        }
        fight.tally
    }))
}

fn waits(sorted: &[Duration]) -> String {
    let at = |share: f64| sorted[(sorted.len() as f64 * share) as usize];
    format!("{:.1?} | {:.1?} | {:.1?}", at(0.5), at(0.999), sorted[sorted.len() - 1])
}

/// Returns how much went wrong.
fn singles(seed: u64, trials: u64, part: Part) -> u64 {
    println!(
        "| bits flipped | trials | supervisor still fine | wrong replies | server lost | \
         typical wait | 99.9% | longest |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    let mut failures = 0;
    for flips in SIZES {
        let start = Instant::now();
        let t = single(seed, trials / SIZES.len() as u64, part, flips);
        let fine = t.trials.saturating_sub(t.toppled) as f64 / t.trials as f64 * 100.0;
        println!(
            "| {flips} | {} | {fine:.1}% | {} of {} | {} | {} |",
            t.trials,
            t.wrong,
            t.requests,
            t.lost,
            waits(&t.waits)
        );
        eprintln!("{part:?} {flips}: {:.0?}", start.elapsed());
        failures += t.wrong + t.lost;
    }
    failures
}

/// Returns how much went wrong.
fn takeovers(seed: u64, trials: u64) -> u64 {
    println!(
        "| bits flipped | trials | supervisors replaced | wrong replies | server lost | \
         typical wait | 99.9% | longest |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    let mut failures = 0;
    for flips in TAKEOVER_SIZES {
        let start = Instant::now();
        let t = takeover(seed, trials / TAKEOVER_SIZES.len() as u64, flips);
        println!(
            "| {flips} | {} | {} | {} of {} | {} | {} |",
            t.trials,
            t.toppled,
            t.wrong,
            t.requests,
            t.lost,
            waits(&t.waits)
        );
        eprintln!("takeover {flips}: {:.0?}", start.elapsed());
        failures += t.wrong + t.lost;
    }
    failures
}

/// Returns how many wrong replies and lost servers there were.
pub fn report(seed: u64, trials: u64) -> u64 {
    println!("The supervisor is hit once, then 20 requests follow.\n");
    println!("**Hit in its data**\n");
    let mut failures = singles(seed, trials, Part::Data);
    if Part::PROGRAM_CAN_BE_HIT {
        println!("\n**Hit in its machine code and constants**\n");
        failures += singles(seed, trials, Part::Program);
    } else {
        println!("\nThis system does not let machine code be changed; Linux does.");
    }

    println!("\nThe supervisor is ended, and the next one is hit while it takes over.\n");
    failures += takeovers(seed, trials);

    println!("\n{LIVE_FLIPS} flips in one of all four processes every {LIVE_REQUESTS} requests.\n");
    let start = Instant::now();
    let t = storm(seed, trials);
    println!(
        "| wrecks | supervisors replaced | engines replaced | requests | wrong replies | \
         server lost | typical wait | 99.9% | longest |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    println!(
        "| {} | {} | {} | {} | {} | {} | {} |",
        t.trials,
        t.toppled,
        t.rebuilt,
        t.requests,
        t.wrong,
        t.lost,
        waits(&t.waits)
    );
    for (what, n) in [("a wrong reply", t.wrong), ("a lost server", t.lost)] {
        let (low, high) = wilson(n, t.trials);
        println!("\nWrecks that led to {what}: {:.3}% to {:.3}%.", low * 100.0, high * 100.0);
    }
    eprintln!("storm: {:.0?}", start.elapsed());
    failures + t.wrong + t.lost
}
