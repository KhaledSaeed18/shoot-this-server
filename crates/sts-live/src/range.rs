//! The range itself: applies shots, keeps both servers busy, and tells every
//! open page what happened.

use crate::contestant::Contestant;
use crate::json;
use crate::limit::{Bucket, PerVisitor, Rule};
use crate::web::PAGE;
use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use sts_core::host::get;
use sts_core::{Mirrored, Plain, Rng};
use sts_crew::Part;

/// One round: shots land, both servers answer one request, repairs run.
const ROUND: Duration = Duration::from_millis(20);
/// Shots per second from everyone together. Ten times more fire would shorten
/// the protected server's life ten thousand times.
const EVERYONE: Rule = Rule { rate: 100.0, burst: 200.0 };
const ONE_VISITOR: Rule = Rule { rate: 20.0, burst: 50.0 };
/// Processes wrecked per second.
const WRECKS: Rule = Rule { rate: 1.0, burst: 1.0 };
const WRECKS_EACH: Rule = Rule { rate: 0.5, burst: 2.0 };
const QUESTIONS: Rule = Rule { rate: 5.0, burst: 20.0 };
const MOST_WATCHERS: usize = 400;

pub enum Side {
    Unprotected,
    Protected,
}

/// What a visitor can wreck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Victim {
    /// One engine of each server.
    Engine,
    /// Only the protected server has one.
    Supervisor,
}

pub enum Answer {
    Reply(Vec<u8>),
    /// The server answered, but wrongly, so the reply was thrown away.
    Blocked,
    Down,
    TooFast,
}

struct State {
    rng: Rng,
    unprotected: Contestant<Plain>,
    protected: Contestant<Mirrored>,
    /// Shots waiting for the next round.
    pending: u32,
    pending_wreck: Option<Victim>,
    shots: u64,
    everyone: Bucket,
    shooters: PerVisitor,
    wrecks: Bucket,
    wreckers: PerVisitor,
    askers: PerVisitor,
    watchers: Vec<SyncSender<Arc<str>>>,
}

pub struct Range {
    state: Mutex<State>,
}

/// Changes whenever the page does, so that a page left open across an update
/// knows to reload instead of misreading new messages.
fn page_version() -> u32 {
    PAGE.bytes().fold(0x811C_9DC5, |hash, b| (hash ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

impl Range {
    /// `program` is what engines are started from; see [`sts_crew::Launcher`].
    pub fn new(program: &Path) -> io::Result<Self> {
        let now = Instant::now();
        let since_1970 = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos() as u64);
        Ok(Range {
            state: Mutex::new(State {
                rng: Rng::new(since_1970),
                unprotected: Contestant::bare("unprotected", program)?,
                protected: Contestant::guarded("protected", program)?,
                pending: 0,
                pending_wreck: None,
                shots: 0,
                everyone: Bucket::new(EVERYONE, now),
                shooters: PerVisitor::new(ONE_VISITOR),
                wrecks: Bucket::new(WRECKS, now),
                wreckers: PerVisitor::new(WRECKS_EACH),
                askers: PerVisitor::new(QUESTIONS),
                watchers: Vec::new(),
            }),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock is a bug in trusted code; stop then.
        self.state.lock().expect("the range broke")
    }

    /// Queues up to `wanted` shots and returns how many were allowed.
    pub fn shoot(&self, visitor: IpAddr, wanted: u32) -> u32 {
        let now = Instant::now();
        let mut state = self.state();
        let own = state.shooters.take(visitor, wanted, now);
        let granted = state.everyone.take(own, EVERYONE, now);
        state.pending += granted;
        granted
    }

    /// Wrecks something in the next round, if allowed.
    pub fn wreck(&self, visitor: IpAddr, victim: Victim) -> bool {
        let now = Instant::now();
        let mut state = self.state();
        let own = state.wreckers.take(visitor, 1, now);
        let granted = state.wrecks.take(own, WRECKS, now) > 0;
        if granted {
            state.pending_wreck = Some(victim);
        }
        granted
    }

    /// Passes a visitor's request to one of the servers.
    pub fn ask(&self, visitor: IpAddr, side: &Side, request: &[u8]) -> Answer {
        let mut state = self.state();
        if state.askers.take(visitor, 1, Instant::now()) == 0 {
            return Answer::TooFast;
        }
        let answer = match side {
            Side::Unprotected => state.unprotected.ask(request, false),
            Side::Protected => state.protected.ask(request, false),
        };
        match answer {
            Some(Ok(reply)) => Answer::Reply(reply),
            Some(Err(())) => Answer::Blocked,
            None => Answer::Down,
        }
    }

    /// Joins the audience. The first message describes everything.
    pub fn watch(&self) -> Option<(Arc<str>, Receiver<Arc<str>>)> {
        let mut state = self.state();
        if state.watchers.len() >= MOST_WATCHERS {
            return None;
        }
        let (sender, receiver) = sync_channel(20);
        state.watchers.push(sender);
        let sides = [state.unprotected.snapshot(), state.protected.snapshot()];
        let first = format!(
            "{{\"page\":{},\"code\":{},\"shots\":{},\"watching\":{},\"start\":{}}}",
            page_version(),
            Part::PROGRAM_CAN_BE_HIT,
            state.shots,
            state.watchers.len(),
            json::list(sides)
        );
        Some((first.into(), receiver))
    }

    pub fn run(&self) {
        // Every page gets asked for, so that damage anywhere is found. Open pages
        // hear about it once per turn, ten times a second.
        let traffic = ["/visits", "/prime?n=7919", "/missing", "/prime?n=7921", "/"].map(get);
        let mut next = Instant::now();
        loop {
            for request in &traffic {
                self.round(request);
                next += ROUND;
                match next.checked_duration_since(Instant::now()) {
                    Some(rest) => std::thread::sleep(rest),
                    None => next = Instant::now(), // Fell behind, perhaps asleep.
                }
            }
            self.broadcast();
        }
    }

    pub fn round(&self, request: &[u8]) {
        let mut guard = self.state();
        let state = &mut *guard;
        // Spread a burst over several rounds, as a real gun would.
        let shots = state.pending.min(4);
        state.pending -= shots;
        state.shots += u64::from(shots);
        for _ in 0..shots {
            state.unprotected.shoot(&mut state.rng);
            state.protected.shoot(&mut state.rng);
        }
        // Last, so that the damage lands while the engines answer.
        match state.pending_wreck.take() {
            Some(Victim::Engine) => {
                state.unprotected.wreck(&mut state.rng);
                state.protected.wreck(&mut state.rng);
            }
            Some(Victim::Supervisor) => state.protected.wreck_supervisor(&mut state.rng),
            None => {}
        }
        state.unprotected.ask(request, true);
        state.protected.ask(request, true);
        state.unprotected.settle();
        state.protected.settle();
    }

    pub fn broadcast(&self) {
        let mut guard = self.state();
        let state = &mut *guard;
        let sides = [state.unprotected.update(), state.protected.update()];
        let message: Arc<str> = format!(
            "{{\"shots\":{},\"watching\":{},\"now\":{}}}",
            state.shots,
            state.watchers.len(),
            json::list(sides)
        )
        .into();
        // A page that stopped reading is dropped; its browser will reconnect.
        state.watchers.retain(|w| {
            !matches!(
                w.try_send(Arc::clone(&message)),
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_))
            )
        });
    }
}
