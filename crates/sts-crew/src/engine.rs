//! One engine: a process that runs the server and may be destroyed at any time.
//! Nothing in here is trusted.

use crate::protocol::{self, Message};
use std::io;
use std::ops::Range;
use std::sync::mpsc::{Receiver, channel};
use sts_core::{Memory, Mirrored, Outcome, Plain, Rng, Secded, Voted, serve};

/// The argument that turns a program into an engine, followed by the memory kind.
pub const ENGINE: &str = "--sts-engine";

/// Call this first in `main`. If a supervisor started this program as an engine,
/// it runs until it is told to stop and never returns.
pub fn run_if_asked() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(ENGINE) {
        return false;
    }
    let result = match args.next().as_deref() {
        Some(Plain::NAME) => run::<Plain>(),
        Some(Secded::NAME) => run::<Secded>(),
        Some(Voted::NAME) => run::<Voted>(),
        Some(Mirrored::NAME) => run::<Mirrored>(),
        _ => Err(io::Error::other("unknown memory kind")),
    };
    std::process::exit(i32::from(result.is_err()));
}

fn run<M: Memory>() -> io::Result<()> {
    sts_gun::die_quietly();
    let (pass_on, orders) = channel();
    // Orders are read on their own thread, so that damage can land while the
    // main thread is in the middle of a request.
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut targets = Vec::new();
        loop {
            match protocol::read(&mut stdin) {
                Ok(order) if order.kind == protocol::FIRE => fire(&targets, &order),
                Ok(order) => {
                    if order.kind == protocol::AIM {
                        targets = sts_gun::targets().unwrap_or_default();
                    }
                    if pass_on.send(order).is_err() {
                        std::process::exit(1);
                    }
                }
                // The supervisor closed the line or is gone.
                Err(_) => std::process::exit(0),
            }
        }
    });
    work::<M>(&orders)
}

fn work<M: Memory>(orders: &Receiver<Message>) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    let mut memory: Option<M> = None;
    while let Ok(order) = orders.recv() {
        let body = match (order.kind, &mut memory) {
            (protocol::LOAD, _) => {
                memory = Some(M::from_image(&order.body));
                protocol::digest(&order.body).to_le_bytes().to_vec()
            }
            // The other thread has already done it.
            (protocol::AIM, _) => Vec::new(),
            (protocol::ASK, Some(m)) => answer(m, &order.body),
            (protocol::IMAGE, Some(m)) => m.image().unwrap_or_default(),
            (protocol::RAW, Some(m)) => m.raw(),
            (protocol::FLIP, Some(m)) => {
                for bit in order.body.as_chunks::<4>().0 {
                    m.flip(u32::from_le_bytes(*bit) as usize);
                }
                continue;
            }
            (protocol::FREEZE, _) => loop {
                std::thread::park();
            },
            _ => return Err(io::Error::other("order out of place")),
        };
        protocol::write(&mut stdout, order.kind, order.number, &body)?;
    }
    Ok(())
}

/// Serves one request, repairs the arena, and reports the outcome together with
/// a fingerprint of the state it left behind.
fn answer<M: Memory>(m: &mut M, request: &[u8]) -> Vec<u8> {
    let outcome = serve(m, request);
    let image = m.scrub().and_then(|()| m.image());
    let (status, text, image) = match (outcome, image) {
        (Outcome::Reply(reply), Ok(image)) => (protocol::REPLIED, reply, image),
        (Outcome::Hang, _) => (protocol::CRASHED, b"got stuck in an endless loop".into(), vec![]),
        (Outcome::Crash(trap), _) | (_, Err(trap)) => {
            (protocol::CRASHED, trap.to_string().into_bytes(), vec![])
        }
    };
    let mut body = vec![status];
    body.extend(protocol::digest(&image).to_le_bytes());
    body.extend(text);
    body
}

fn fire(targets: &[Range<usize>], order: &Message) {
    let Some((seed, count)) = order.body.split_first_chunk::<8>() else { return };
    let Some(count) = count.first_chunk::<4>() else { return };
    let mut rng = Rng::new(u64::from_le_bytes(*seed));
    // SAFETY: this process exists to be destroyed, and the supervisor checks
    // everything it says.
    #[allow(unsafe_code)]
    unsafe {
        sts_gun::flip(targets, u32::from_le_bytes(*count), &mut rng);
    }
}
