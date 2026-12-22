//! One engine: a process that runs the server and may be destroyed at any time.
//! Nothing in here is trusted.
//!
//! An engine belongs to nobody. It waits where it can be found, and if one
//! supervisor dies it takes orders from the next.

use crate::proof::{proof, seal};
use crate::protocol::{self, Message};
use crate::state::{State, after, fingerprint};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
use sts_core::{Memory, Mirrored, Outcome, Plain, Rng, Secded, Voted, serve};
use sts_gun::{Gun, Part};

/// The argument that turns a program into an engine. The memory kind, the place in
/// the crew and the file for the process number follow.
pub const ENGINE: &str = "--sts-engine";
/// An engine that hears nothing for this long leaves. A supervisor speaks to each at
/// least once a second. Whether somebody is still on the line does not count, because
/// the system does not always tell when a caller has died.
const ABANDONED: Duration = Duration::from_secs(30);

pub fn run(memory: &str, place: &str, pid_file: &Path) -> io::Result<()> {
    let place = place.parse().map_err(io::Error::other)?;
    match memory {
        Plain::NAME => run_with::<Plain>(place, pid_file),
        Secded::NAME => run_with::<Secded>(place, pid_file),
        Voted::NAME => run_with::<Voted>(place, pid_file),
        Mirrored::NAME => run_with::<Mirrored>(place, pid_file),
        _ => Err(io::Error::other("unknown memory kind")),
    }
}

/// An order, and where its answer goes.
type Job = (Message, Arc<File>);

fn run_with<M: Memory>(place: usize, pid_file: &Path) -> io::Result<()> {
    // First of all, and not done by whoever started this. A child begins as a copy of a
    // supervisor that may be ruined. If it hangs there it must go together with that
    // one, or it would hold the lines of all engines for good.
    sts_gun::leave_group()?;
    sts_gun::die_quietly();
    std::fs::write(pid_file, std::process::id().to_string())?;
    // Input and output are sockets that already listen, so nobody can call too
    // early.
    let line = UnixListener::from(io::stdin().as_fd().try_clone_to_owned()?);
    let gun_line = UnixListener::from(io::stdout().as_fd().try_clone_to_owned()?);
    let gun = Gun::new()?;
    let (ready, started) = channel();
    let (pass_on, jobs) = channel();
    let orders = pass_on.clone();
    let note = File::create(pid_file.with_extension("note"))?;
    // Room for it now, so that it fits even if the disk is full by then.
    note.write_all_at(&0u64.to_le_bytes(), 0)?;
    listen(line, ready.clone(), move |order, back| {
        !protocol::is_harmless(order.kind) || orders.send((order, back)).is_ok()
    });
    let hits = take_hits(gun, move |order, back| pass_on.send((order, back)).is_ok());
    listen(gun_line, ready, hits);
    // Nobody knows what a ruined process will ask of the system, so from here on
    // it can ask for almost nothing.
    for _ in 0..2 {
        started.recv().map_err(io::Error::other)?;
    }
    sts_gun::cage()?;
    work::<M>(place, &jobs, &note);
    Ok(())
}

/// Takes calls on a thread of its own, one caller at a time, and counts them in
/// `callers`. It goes on while the main thread is busy, so damage can land in the
/// middle of a request.
pub fn listen(
    line: UnixListener,
    ready: Sender<()>,
    mut on: impl FnMut(Message, Arc<File>) -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        let _ = ready.send(());
        loop {
            let Ok((caller, _)) = line.accept() else { std::process::exit(1) };
            let caller = Arc::new(File::from(OwnedFd::from(caller)));
            while let Ok(order) = protocol::read(&mut &*caller) {
                if !on(order, Arc::clone(&caller)) {
                    std::process::exit(1);
                }
            }
        }
    });
}

/// Handles the orders that ruin this process. The others go to `rest`.
pub fn take_hits(
    mut gun: Gun,
    mut rest: impl FnMut(Message, Arc<File>) -> bool + Send,
) -> impl FnMut(Message, Arc<File>) -> bool + Send {
    move |order, back| match order.kind {
        protocol::AIM => {
            gun.aim().is_ok() && protocol::write(&mut &*back, order.kind, order.number, &[]).is_ok()
        }
        protocol::FIRE => {
            // The process that was aimed at may have been replaced since.
            let aimed = gun.targets(Part::All).next().is_some() || gun.aim().is_ok();
            fire(&gun, &order);
            aimed && protocol::write(&mut &*back, order.kind, order.number, &[]).is_ok()
        }
        _ => rest(order, back),
    }
}

fn fire(gun: &Gun, order: &Message) {
    let Some((seed, rest)) = order.body.split_first_chunk::<8>() else { return };
    let Some((count, part)) = rest.split_first_chunk::<4>() else { return };
    let Some(part) = part.first().and_then(|&p| Part::from_byte(p)) else { return };
    let mut rng = Rng::new(u64::from_le_bytes(*seed));
    // SAFETY: this process exists to be destroyed, and others check everything it
    // says.
    #[allow(unsafe_code)]
    unsafe {
        gun.fire(part, u32::from_le_bytes(*count), &mut rng);
    }
}

struct Worker<'a, M> {
    place: usize,
    memory: M,
    /// Encoded [`State`]s now and before the last question, in case it must be
    /// taken back.
    now: Vec<u8>,
    before: Vec<u8>,
    /// Of the state now.
    history: u64,
    note: &'a File,
}

/// Where the outside can read it, to know which engines are worth keeping. Nobody else
/// has to be trusted for that.
fn write_down(note: &File, history: u64) {
    let _ = note.write_all_at(&history.to_le_bytes(), 0);
}

fn work<M: Memory>(place: usize, jobs: &Receiver<Job>, note: &File) {
    let mut worker: Option<Worker<M>> = None;
    while let Ok((order, back)) = jobs.recv_timeout(ABANDONED) {
        let body = match (order.kind, &mut worker) {
            // Only once, so that nobody can make it forget.
            (protocol::LOAD, None) => {
                if let Some(state) = State::decode(&order.body) {
                    let memory = M::from_image(&state.image);
                    let (now, before) = (order.body.clone(), order.body);
                    write_down(note, state.history);
                    let history = state.history;
                    worker = Some(Worker { place, memory, now, before, history, note });
                }
                worker.as_ref().map_or(Vec::new(), |w| w.fingerprint().to_vec())
            }
            (protocol::ASK, Some(w)) => w.answer(&order.body),
            (protocol::STATE, Some(w)) => w.now.clone(),
            (protocol::BEFORE, Some(w)) => w.before.clone(),
            (protocol::RAW, Some(w)) => w.memory.raw(),
            (protocol::FLIP, Some(w)) => {
                for bit in order.body.as_chunks::<4>().0 {
                    w.memory.flip(u32::from_le_bytes(*bit) as usize);
                }
                Vec::new()
            }
            (protocol::FREEZE, _) => {
                let _ = protocol::write(&mut &*back, order.kind, order.number, &[]);
                loop {
                    std::thread::park();
                }
            }
            _ => continue,
        };
        // If this fails the caller is gone, and the next one will ask again.
        let _ = protocol::write(&mut &*back, order.kind, order.number, &body);
    }
}

impl<M: Memory> Worker<'_, M> {
    /// Serves one request, repairs the arena, and reports the outcome together
    /// with a fingerprint of the state it left behind.
    fn answer(&mut self, body: &[u8]) -> Vec<u8> {
        let (key, rest) = body.split_first_chunk().unwrap_or((&[0; 8], &[]));
        let (given, request) = rest.split_first_chunk().unwrap_or((&[0; 8], &[]));
        let (key, given) = (u64::from_le_bytes(*key), u64::from_le_bytes(*given));
        if seal(key, request) != given {
            return self.report(protocol::REFUSED, b"");
        }
        if key != 0
            && let Some(state) = State::decode(&self.now)
            && state.seal == given
        {
            return self.report(protocol::REPLIED, &state.answer);
        }
        let outcome = serve(&mut self.memory, request);
        let image = self.memory.scrub().and_then(|()| self.memory.image());
        match (outcome, image) {
            (Outcome::Reply(answer), Ok(image)) => {
                let history = after(self.history, given);
                let seal = if key == 0 { 0 } else { given };
                let state = State { history, seal, answer, image };
                self.before = std::mem::replace(&mut self.now, state.encode());
                self.history = history;
                // Before anybody hears the answer.
                write_down(self.note, history);
                self.report(protocol::REPLIED, &state.answer)
            }
            (Outcome::Hang, _) => self.report(protocol::CRASHED, b"got stuck in an endless loop"),
            (Outcome::Crash(trap), _) | (_, Err(trap)) => {
                self.report(protocol::CRASHED, trap.to_string().as_bytes())
            }
        }
    }

    fn report(&self, status: u8, text: &[u8]) -> Vec<u8> {
        let proof = proof(self.place, self.history, text).to_le_bytes();
        [&[status], self.fingerprint().as_slice(), text, &proof].concat()
    }

    /// Of the state now. If that was damaged in here, nobody will agree with this.
    fn fingerprint(&self) -> [u8; 8] {
        fingerprint(&self.now).unwrap_or(0).to_le_bytes()
    }
}
