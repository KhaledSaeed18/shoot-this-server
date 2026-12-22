//! The trusted part: it compares the engines and replaces the one that is wrong.
//! Everything here must stay small, because nothing checks it.

use crate::engine::ENGINE;
use crate::protocol;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long to listen to one engine before looking at the next.
const SLICE: Duration = Duration::from_millis(1);
/// Once most engines agree, the others get only this much longer.
const GRACE: Duration = Duration::from_millis(100);
/// Starting a process takes far longer than answering.
const STARTING: Duration = Duration::from_secs(10);

/// How to start a crew.
#[derive(Clone)]
pub struct Launcher {
    /// A program whose `main` begins with [`run_if_asked`](crate::run_if_asked).
    pub program: PathBuf,
    /// The kind of memory each engine uses, such as `Mirrored::NAME`.
    pub memory: &'static str,
    /// The state a completely new server starts from.
    pub image: Vec<u8>,
    pub engines: usize,
    /// How long to wait for most engines to agree. Generous, because a busy
    /// computer must not look like a dead crew.
    pub patience: Duration,
}

pub(crate) struct Engine {
    pub(crate) child: Child,
    line: UnixStream,
    /// Bytes that arrived but are not a whole message yet.
    inbox: Vec<u8>,
}

impl Engine {
    fn start(launcher: &Launcher, image: &[u8]) -> io::Result<Self> {
        // One at a time: otherwise an engine could inherit its neighbour's line
        // in the instant before that line is marked private.
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let guard = ONE_AT_A_TIME.lock();
        let (line, theirs) = UnixStream::pair()?;
        let input: OwnedFd = theirs.try_clone()?.into();
        let output: OwnedFd = theirs.into();
        let child = Command::new(&launcher.program)
            .args([ENGINE, launcher.memory])
            .env_clear()
            .stdin(Stdio::from(input))
            .stdout(Stdio::from(output))
            .stderr(Stdio::null())
            .spawn()?;
        drop(guard);
        let mut engine = Engine { child, line, inbox: Vec::new() };
        engine.send(protocol::LOAD, 0, image)?;
        let loaded = engine.wait(protocol::LOAD, 0, Instant::now() + STARTING);
        if loaded.as_deref() == Ok(protocol::digest(image).to_le_bytes().as_slice()) {
            return Ok(engine);
        }
        let _ = engine.child.kill();
        let end = engine.child.wait()?;
        let what = loaded.map_or_else(|cause| format!("{cause:?}"), |_| "wrong state".into());
        Err(io::Error::other(format!("a new engine did not start: {what}, {end}")))
    }

    pub(crate) fn send(&mut self, kind: u8, number: u32, body: &[u8]) -> io::Result<()> {
        self.line.set_write_timeout(Some(GRACE))?;
        protocol::write(&mut self.line, kind, number, body)
    }

    /// Reads what has arrived, waiting at most [`SLICE`]. `None` means the answer
    /// is not complete yet.
    fn listen(&mut self, kind: u8, number: u32) -> Option<Result<Vec<u8>, Cause>> {
        let mut buffer = [0; 4096];
        let read =
            self.line.set_read_timeout(Some(SLICE)).and_then(|()| self.line.read(&mut buffer));
        match read {
            Ok(0) => return Some(Err(Cause::Died)),
            Ok(n) => self.inbox.extend(&buffer[..n]),
            Err(e) => match e.kind() {
                io::ErrorKind::WouldBlock
                | io::ErrorKind::TimedOut
                | io::ErrorKind::Interrupted => return None,
                _ => return Some(Err(Cause::Died)),
            },
        }
        loop {
            match protocol::take(&mut self.inbox) {
                Ok(None) => return None,
                Ok(Some(m)) if (m.kind, m.number) == (kind, number) => return Some(Ok(m.body)),
                // A late answer to an earlier question. Nobody waits for it now.
                Ok(Some(m)) if m.number < number => {}
                _ => return Some(Err(Cause::Died)),
            }
        }
    }

    fn wait(&mut self, kind: u8, number: u32, until: Instant) -> Result<Vec<u8>, Cause> {
        while Instant::now() < until {
            if let Some(answer) = self.listen(kind, number) {
                return answer;
            }
        }
        Err(Cause::Silent)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Why an engine was replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// It answered, but its peers agreed on something else.
    Outvoted,
    /// It noticed its own damage and said so.
    GaveUp,
    /// Its process ended, or sent nonsense.
    Died,
    /// It did not answer in time.
    Silent,
    /// Nothing was wrong; it was simply its turn.
    Renewed,
    /// Its peers were lost, so it went back one request together with them.
    Rewound,
}

#[derive(Clone, Copy, Debug)]
pub struct Replaced {
    pub engine: usize,
    pub cause: Cause,
    /// From noticing the trouble to the new engine being ready.
    pub took: Duration,
}

/// The server is gone, and its state with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lost {
    /// Most engines agree that the server program itself stopped, and why.
    Stopped(String),
    /// Too few engines agree on anything.
    NoMajority,
}

type Answer = Option<Result<Vec<u8>, Cause>>;

pub struct Crew {
    launcher: Launcher,
    pub(crate) engines: Vec<Option<Engine>>,
    /// Why each empty place is empty, and since when.
    gone: Vec<Option<(Cause, Instant)>>,
    lost: Option<Lost>,
    /// Fingerprint of the state most engines last agreed on. With it, a single
    /// engine is enough to prove what the state is.
    agreed: u64,
    number: u32,
    replaced: Vec<Replaced>,
}

impl Crew {
    pub fn new(launcher: Launcher) -> io::Result<Self> {
        let mut crew = Crew {
            engines: Vec::new(),
            gone: Vec::new(),
            lost: None,
            agreed: 0,
            number: 0,
            replaced: Vec::new(),
            launcher,
        };
        crew.start_over()?;
        Ok(crew)
    }

    /// A completely new server that remembers nothing.
    pub fn start_over(&mut self) -> io::Result<()> {
        self.engines.clear();
        for _ in 0..self.launcher.engines {
            self.engines.push(Some(Engine::start(&self.launcher, &self.launcher.image)?));
        }
        self.gone = vec![None; self.launcher.engines];
        self.agreed = protocol::digest(&self.launcher.image);
        self.lost = None;
        Ok(())
    }

    /// Puts one request to all engines and returns the reply that most of them
    /// agree on. Call [`heal`](Self::heal) afterwards; keeping it apart means the
    /// client need not wait for repairs.
    ///
    /// Once the server is lost it stays lost until [`start_over`](Self::start_over).
    pub fn ask(&mut self, request: &[u8]) -> Result<Vec<u8>, Lost> {
        self.ask_during(request, |_| {})
    }

    /// Like [`ask`](Self::ask), and runs `during` while the engines are working.
    pub fn ask_during(
        &mut self,
        request: &[u8],
        during: impl FnOnce(&mut Self),
    ) -> Result<Vec<u8>, Lost> {
        self.still_here()?;
        let first = self.vote(request, during);
        // A crew of one has nobody to learn from.
        if first.is_ok() || self.engines.len() == 1 {
            return first.or_else(|lost| self.lose(lost));
        }
        let again = self.rewind().and_then(|()| self.vote(request, |_| {}));
        again.or_else(|lost| self.lose(lost))
    }

    fn vote(&mut self, request: &[u8], during: impl FnOnce(&mut Self)) -> Result<Vec<u8>, Lost> {
        self.order_all(protocol::ASK, request);
        during(self);
        let answers =
            self.collect(protocol::ASK, self.launcher.patience, |a| majority(a).is_some());
        // If the vote fails, nobody is dismissed yet: anyone may still know the
        // state before it.
        let Some(winner) = majority(&answers) else { return Err(Lost::NoMajority) };
        let reply = match winner.split_first_chunk::<9>() {
            Some(([protocol::REPLIED, state @ ..], reply)) => {
                self.agreed = u64::from_le_bytes(*state);
                reply.to_vec()
            }
            Some(([protocol::CRASHED, ..], reason)) => {
                return Err(Lost::Stopped(String::from_utf8_lossy(reason).into()));
            }
            _ => return Err(Lost::NoMajority),
        };
        self.dismiss_unless(&answers, |vote| vote == winner);
        Ok(reply)
    }

    /// Takes the last request back: everyone starts again from the state before
    /// it, which any single engine can supply.
    fn rewind(&mut self) -> Result<(), Lost> {
        let image = self.agreed_state(protocol::BEFORE)?;
        for i in 0..self.engines.len() {
            self.dismiss(i, Cause::Rewound);
        }
        self.refill(&image);
        Ok(())
    }

    /// Fills empty places with new engines that continue from the state the
    /// others agree on.
    pub fn heal(&mut self) -> Result<(), Lost> {
        self.still_here()?;
        if self.engines.iter().any(Option::is_none) {
            let image = self.agreed_state(protocol::IMAGE).or_else(|lost| self.lose(lost))?;
            self.refill(&image);
        }
        Ok(())
    }

    /// Replaces an engine that seems fine. Damage that has not shown itself yet
    /// disappears with the old process. Asking everyone for the state also finds
    /// out in good time who could not hand it over in an emergency.
    pub fn renew(&mut self, engine: usize) -> Result<(), Lost> {
        self.still_here()?;
        let image = self.agreed_state(protocol::IMAGE).or_else(|lost| self.lose(lost))?;
        self.dismiss(engine, Cause::Renewed);
        self.refill(&image);
        Ok(())
    }

    /// The engines replaced since the last call.
    pub fn take_replaced(&mut self) -> Vec<Replaced> {
        std::mem::take(&mut self.replaced)
    }

    /// Everything each engine stores, for drawing. Not part of any decision.
    pub fn raw(&mut self) -> Vec<Option<Vec<u8>>> {
        self.order_all(protocol::RAW, &[]);
        let answers = self.collect(protocol::RAW, GRACE, |a| majority(a).is_some());
        answers.into_iter().map(|a| a.and_then(Result::ok)).collect()
    }

    /// The state with the fingerprint everyone agreed on, from whoever has it.
    /// Engines that cannot supply it are dismissed.
    fn agreed_state(&mut self, which: u8) -> Result<Vec<u8>, Lost> {
        let agreed = self.agreed;
        let right = |image: &Vec<u8>| protocol::digest(image) == agreed;
        let one_is_right = |a: &[Answer]| a.iter().flatten().flatten().any(right);
        self.order_all(which, &[]);
        let answers = self.collect(which, self.launcher.patience, one_is_right);
        self.dismiss_unless(&answers, right);
        answers.into_iter().flatten().flatten().find(right).ok_or(Lost::NoMajority)
    }

    fn still_here(&self) -> Result<(), Lost> {
        self.lost.clone().map_or(Ok(()), Err)
    }

    fn lose<T>(&mut self, lost: Lost) -> Result<T, Lost> {
        self.lost = Some(lost.clone());
        Err(lost)
    }

    fn order_all(&mut self, kind: u8, body: &[u8]) {
        self.number = self.number.wrapping_add(1);
        for engine in self.engines.iter_mut().flatten() {
            // A failure shows up again when there is nothing to read.
            let _ = engine.send(kind, self.number, body);
        }
    }

    /// Waits for everybody, but not for long once `enough` finds what it needs.
    fn collect(
        &mut self,
        kind: u8,
        patience: Duration,
        enough: impl Fn(&[Answer]) -> bool,
    ) -> Vec<Answer> {
        let mut until = Instant::now() + patience;
        let mut hurry = false;
        let mut answers: Vec<Answer> =
            self.gone.iter().map(|gone| gone.map(|(cause, _)| Err(cause))).collect();
        while answers.iter().any(Option::is_none) && Instant::now() < until {
            for (engine, answer) in self.engines.iter_mut().zip(&mut answers) {
                if let (Some(engine), None) = (engine, &answer) {
                    *answer = engine.listen(kind, self.number);
                }
            }
            if !hurry && enough(&answers) {
                hurry = true;
                until = until.min(Instant::now() + GRACE);
            }
        }
        answers
    }

    pub(crate) fn wait_for(&mut self, engine: usize, kind: u8) {
        if let Some(engine) = &mut self.engines[engine] {
            let _ = engine.wait(kind, 0, Instant::now() + self.launcher.patience);
        }
    }

    fn dismiss_unless(&mut self, answers: &[Answer], right: impl Fn(&Vec<u8>) -> bool) {
        for (i, answer) in answers.iter().enumerate() {
            let cause = match answer {
                Some(Ok(answer)) if right(answer) => continue,
                Some(Ok(a)) if a.first() == Some(&protocol::CRASHED) => Cause::GaveUp,
                Some(Ok(_)) => Cause::Outvoted,
                Some(Err(cause)) => *cause,
                None => Cause::Silent,
            };
            self.dismiss(i, cause);
        }
    }

    fn dismiss(&mut self, engine: usize, cause: Cause) {
        // Dropping the engine kills its process.
        if self.engines[engine].take().is_some() {
            self.gone[engine] = Some((cause, Instant::now()));
        }
    }

    /// If an engine does not start the others carry on, and the next call of
    /// [`heal`](Self::heal) tries again.
    fn refill(&mut self, image: &[u8]) {
        for i in 0..self.engines.len() {
            let Some((cause, since)) = self.gone[i] else { continue };
            if let Ok(engine) = Engine::start(&self.launcher, image) {
                self.fill(i, engine, cause, since);
            }
        }
    }

    fn fill(&mut self, engine: usize, new: Engine, cause: Cause, since: Instant) {
        self.engines[engine] = Some(new);
        self.gone[engine] = None;
        self.replaced.push(Replaced { engine, cause, took: since.elapsed() });
    }
}

/// The answer that more than half of all engines gave.
fn majority(answers: &[Answer]) -> Option<&Vec<u8>> {
    let given = || answers.iter().flatten().flatten();
    given().find(|a| given().filter(|b| a == b).count() > answers.len() / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_majority_is_more_than_half_of_everyone() {
        let a = || Some(Ok(vec![1]));
        let b = || Some(Ok(vec![2]));
        let c = || Some(Ok(vec![3]));
        let gone = || Some(Err(Cause::Died));
        let one = vec![1];
        for answers in [
            vec![a()],
            vec![a(), a(), a()],
            vec![a(), a(), b()],
            vec![a(), b(), a()],
            vec![b(), a(), a()],
            vec![gone(), a(), a()],
            vec![a(), None, a()],
            vec![a(), a(), gone()],
        ] {
            assert_eq!(majority(&answers), Some(&one), "{answers:?}");
        }
        for answers in [
            vec![None],
            vec![gone()],
            vec![a(), b(), c()],
            vec![a(), b(), gone()],
            vec![None, a(), b()],
            // The two missing ones might have agreed on something else.
            vec![a(), gone(), gone()],
            vec![gone(), gone(), gone()],
        ] {
            assert_eq!(majority(&answers), None, "{answers:?}");
        }
    }
}
