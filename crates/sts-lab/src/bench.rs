//! What the protection costs in speed.

use crate::traffic::requests;
use std::hint::black_box;
use std::time::{Duration, Instant};
use sts_core::host::Exchange;
use sts_core::site::SITE;
use sts_core::{Memory, Mirrored, Plain, Secded, Voted, serve};
use sts_crew::{Crew, Launcher};

const ROUNDS: usize = 12;

/// Units of work per second over a short stretch of time.
fn rate(mut work: impl FnMut() -> u64) -> f64 {
    let (start, mut units) = (Instant::now(), 0);
    while start.elapsed() < Duration::from_millis(30) {
        units += work();
    }
    units as f64 / start.elapsed().as_secs_f64()
}

#[derive(Clone, Copy, Default)]
struct Speed {
    instructions: f64,
    scan: f64,
    scan_server: f64,
}

fn measure<M: Memory>(requests: &[Vec<u8>], best: &mut Speed) {
    let mut server = M::from_image(&SITE.image);
    let instructions = rate(|| {
        let mut steps = 0;
        for request in requests {
            let mut exchange = Exchange::new(request);
            black_box(exchange.finish(&mut server));
            steps += exchange.steps();
        }
        steps
    });
    let scan = |size: usize| {
        let mut m = M::from_image(&vec![0x5A; size]);
        rate(|| {
            for _ in 0..64 {
                black_box(&mut m).scrub().expect("undamaged");
            }
            64 * size as u64
        })
    };
    best.instructions = best.instructions.max(instructions);
    best.scan = best.scan.max(scan(65_536));
    best.scan_server = best.scan_server.max(scan(SITE.image.len()));
}

fn row<M: Memory>(speed: Speed, plain: Speed) {
    let size = M::from_image(&SITE.image).raw_bits() as f64 / (SITE.image.len() * 8) as f64;
    print!(
        "| {} | {size:.2}x | {:.0} million | {:.2}x |",
        M::NAME,
        speed.instructions / 1e6,
        plain.instructions / speed.instructions
    );
    if size == 1.0 {
        // Plain memory has nothing to compare, so its repair pass does nothing.
        println!(" - | - |");
    } else {
        let pass = SITE.image.len() as f64 / speed.scan_server * 1e9;
        println!(" {:.1} GB/s | {pass:.0} ns |", speed.scan / 1e9);
    }
}

/// Requests per second, one after another, inside this process and through
/// separate engine processes.
fn processes(requests: &[Vec<u8>]) {
    let mut alone = Mirrored::from_image(&SITE.image);
    let program = std::env::current_exe().expect("this program has a path");
    let mut crews = [1, 3].map(|engines| {
        let (memory, image) = (Mirrored::NAME.into(), SITE.image.clone());
        let patience = Duration::from_secs(5);
        let launcher = Launcher { program: program.clone(), memory, image, engines, patience };
        Crew::new(launcher).expect("engines start")
    });
    let mut best = [0.0f64; 3];
    for _ in 0..ROUNDS {
        best[0] = best[0].max(rate(|| {
            for request in requests {
                black_box(serve(&mut alone, request));
                alone.scrub().expect("undamaged");
            }
            requests.len() as u64
        }));
        for (crew, best) in crews.iter_mut().zip(&mut best[1..]) {
            *best = best.max(rate(|| {
                for request in requests {
                    crew.ask(request).expect("nobody shoots here");
                }
                requests.len() as u64
            }));
        }
    }
    println!("\n| mirrored memory, run by | requests/s | time per request |");
    println!("|---|---|---|");
    for (name, rate) in
        ["this process", "one engine process", "three that must agree"].iter().zip(best)
    {
        println!("| {name} | {rate:.0} | {:.0} µs |", 1e6 / rate);
    }
}

pub fn report() {
    let requests = requests();
    let mut speeds = [Speed::default(); 4];
    // Take turns, so that a busy moment on this computer hits all four alike,
    // and keep each one's best round.
    for _ in 0..ROUNDS {
        measure::<Plain>(&requests, &mut speeds[0]);
        measure::<Secded>(&requests, &mut speeds[1]);
        measure::<Voted>(&requests, &mut speeds[2]);
        measure::<Mirrored>(&requests, &mut speeds[3]);
    }
    println!(
        "| memory | size | instructions/s | slowdown | repair scan, 64 KiB | one pass over this server |"
    );
    println!("|---|---|---|---|---|---|");
    row::<Plain>(speeds[0], speeds[0]);
    row::<Secded>(speeds[1], speeds[0]);
    row::<Voted>(speeds[2], speeds[0]);
    row::<Mirrored>(speeds[3], speeds[0]);
    processes(&requests);
}
