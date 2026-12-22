//! Compares the engines and replaces the one that is wrong.
//!
//! Inside a trusted program nothing checks this code, so it must stay small. As a
//! process of its own it can be destroyed too, so everything the next supervisor
//! needs is with the engines, or in the note next to them.

use crate::engine::ENGINE;
use crate::nest;
use crate::proof::{NEEDED, seal};
use crate::protocol;
use crate::shooter::Shooter;
use crate::state::{State, fingerprint};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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
    pub memory: String,
    /// The state a completely new server starts from.
    pub image: Vec<u8>,
    pub engines: usize,
    /// How long to wait for most engines to agree. Generous, because a busy
    /// computer must not look like a dead crew.
    pub patience: Duration,
}

struct Engine {
    name: String,
    /// Known only to the supervisor that started it.
    child: Option<Child>,
    line: UnixStream,
    /// Bytes that arrived but are not a whole message yet.
    inbox: Vec<u8>,
}

impl Engine {
    /// Calls an engine that is already there.
    fn find(folder: &Path, name: String) -> io::Result<Self> {
        let line = UnixStream::connect(nest::file(folder, &name, "line"))?;
        Ok(Engine { name, child: None, line, inbox: Vec::new() })
    }

    /// Starts a new one that continues from `state`, which must have the
    /// fingerprint `agreed`.
    fn start(
        launcher: &Launcher,
        folder: &Path,
        owner: bool,
        place: usize,
        state: &[u8],
        agreed: u64,
    ) -> io::Result<Self> {
        let name = nest::new_name(place);
        let started = Self::launch(launcher, folder, place, &name).and_then(|child| {
            let mut engine = Engine::find(folder, name.clone())?;
            engine.child = Some(child);
            engine.send(protocol::LOAD, 0, state)?;
            let loaded = engine.wait(protocol::LOAD, 0, Instant::now() + STARTING);
            if loaded.as_deref() == Ok(agreed.to_le_bytes().as_slice()) {
                return Ok(engine);
            }
            let what = loaded.map_or_else(|cause| cause.name(), |_| "wrong state");
            let end = engine.child.as_mut().and_then(|c| c.try_wait().ok()?);
            Err(io::Error::other(format!("a new engine did not start: {what}, {end:?}")))
        });
        if started.is_err() && owner {
            // Not found again by anyone, so it leaves by itself. If this process is not
            // the owner, the outside clears it away.
            nest::forget(folder, &name);
        }
        started
    }

    fn launch(launcher: &Launcher, folder: &Path, place: usize, name: &str) -> io::Result<Child> {
        let _alone = nest::one_at_a_time();
        let line = UnixListener::bind(nest::file(folder, name, "line"))?;
        let gun_line = UnixListener::bind(nest::file(folder, name, "gun"))?;
        Command::new(&launcher.program)
            .args([ENGINE, &launcher.memory, &place.to_string()])
            .arg(nest::file(folder, name, "pid"))
            .env_clear()
            // Out of the supervisor's group, because that ends as a whole.
            .process_group(0)
            .stdin(Stdio::from(OwnedFd::from(line)))
            .stdout(Stdio::from(OwnedFd::from(gun_line)))
            .stderr(Stdio::null())
            .spawn()
    }

    fn send(&mut self, kind: u8, number: u32, body: &[u8]) -> io::Result<()> {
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

impl Cause {
    const ALL: [(Cause, &str); 6] = [
        (Cause::Outvoted, "outvoted"),
        (Cause::GaveUp, "gave-up"),
        (Cause::Died, "died"),
        (Cause::Silent, "silent"),
        (Cause::Renewed, "renewed"),
        (Cause::Rewound, "rewound"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.into_iter().find(|(cause, _)| *cause == self).map_or("", |(_, name)| name)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|(_, known)| *known == name).map(|(cause, _)| cause)
    }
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

/// A reply, and what engines said to vouch for it, by place.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Proven {
    pub reply: Vec<u8>,
    pub proofs: Vec<(usize, u64)>,
}

pub struct Crew {
    launcher: Launcher,
    folder: PathBuf,
    /// Whether this program is trusted. If so it ends engines itself, and they and
    /// the folder go when it goes.
    owner: bool,
    /// An engine that is no longer trusted stays until its replacement is ready.
    /// If the supervisor itself was the damaged one, the next one can still save
    /// the state from it.
    engines: Vec<Option<Engine>>,
    /// Which places need a new engine, why, and since when.
    gone: Vec<Option<(Cause, Instant)>>,
    lost: Option<Lost>,
    /// The state of a new server, made before anybody could hurt this process. Empty,
    /// and refused by every engine, if it was not told to begin one.
    fresh: Vec<u8>,
    /// Fingerprint of the state most engines last agreed on. With it, a single
    /// engine is enough to prove what the state is.
    agreed: u64,
    /// The same fingerprint, where the next supervisor can find it.
    note: File,
    number: u32,
    replaced: Vec<Replaced>,
}

impl Crew {
    pub fn new(launcher: Launcher) -> io::Result<Self> {
        let mut crew = Self::empty(launcher, nest::create()?, true, Some(0))?;
        crew.start_over()?;
        Ok(crew)
    }

    /// Starts a new server in `folder`, which must be empty. Its history begins with
    /// that number.
    pub(crate) fn begin(launcher: Launcher, folder: &Path, history: u64) -> io::Result<Self> {
        let mut crew = Self::empty(launcher, folder.into(), false, Some(history))?;
        crew.start_over()?;
        Ok(crew)
    }

    /// Takes over the engines in `folder` from a supervisor that is gone. Fails if none
    /// is alive, or if it cannot be proven which state is right.
    pub(crate) fn adopt(launcher: Launcher, folder: &Path) -> io::Result<Self> {
        let mut crew = Self::empty(launcher, folder.into(), false, None)?;
        // Oldest first, so the newest in each place stays.
        for (place, name) in nest::engines(folder)? {
            if let Some(engine) = crew.engines.get_mut(place) {
                *engine = Engine::find(folder, name).ok();
                crew.gone[place] = engine.is_none().then(|| (Cause::Died, Instant::now()));
            }
        }
        let mut noted = [0; 8];
        let _ = crew.note.read_exact_at(&mut noted, 0);
        crew.agreed = u64::from_le_bytes(noted);
        crew.order_all(protocol::STATE, &[]);
        let patience = crew.launcher.patience;
        let answers =
            crew.collect(protocol::STATE, patience, |a| majority(a, |state| state).is_some());
        // Most engines need no proof. The note decides when there are not enough
        // left, or when the last question reached only some of them.
        let state = majority(&answers, |state| state).cloned();
        let state = state.or_else(|| crew.find_agreed(&answers));
        let state = state.or_else(|| crew.ask_agreed(protocol::BEFORE));
        let state = state.ok_or_else(|| io::Error::other("nobody can prove the state"))?;
        crew.agree(fingerprint(&state).ok_or_else(|| io::Error::other("a damaged state"))?);
        crew.dismiss_unless(protocol::STATE, &answers, |theirs| *theirs == state);
        crew.refill(&state);
        Ok(crew)
    }

    fn empty(
        launcher: Launcher,
        folder: PathBuf,
        owner: bool,
        history: Option<u64>,
    ) -> io::Result<Self> {
        let note = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(folder.join("agreed"))?;
        Ok(Crew {
            engines: (0..launcher.engines).map(|_| None).collect(),
            gone: vec![Some((Cause::Died, Instant::now())); launcher.engines],
            lost: None,
            agreed: 0,
            number: 0,
            replaced: Vec::new(),
            fresh: history.map(|h| State::new(&launcher.image, h).encode()).unwrap_or_default(),
            launcher,
            folder,
            owner,
            note,
        })
    }

    /// A completely new server that remembers nothing.
    pub fn start_over(&mut self) -> io::Result<()> {
        let state = self.fresh.clone();
        self.agree(fingerprint(&state).ok_or_else(|| io::Error::other("a damaged state"))?);
        for i in 0..self.engines.len() {
            let new = self.start(i, &state)?;
            self.replace(i, new);
        }
        self.lost = None;
        Ok(())
    }

    /// For hurting the engines.
    pub fn shooter(&self) -> Shooter {
        Shooter::new(&self.folder)
    }

    fn agree(&mut self, state: u64) {
        self.agreed = state;
        // Without the note everything still works, unless several things break at
        // once.
        let _ = self.note.write_all_at(&state.to_le_bytes(), 0);
    }

    /// Puts one request to all engines and returns the reply that most of them
    /// agree on. Call [`heal`](Self::heal) afterwards; keeping it apart means the
    /// client need not wait for repairs.
    ///
    /// Once the server is lost it stays lost until [`start_over`](Self::start_over).
    pub fn ask(&mut self, request: &[u8]) -> Result<Vec<u8>, Lost> {
        self.ask_once(0, request, || {})
    }

    /// Like [`ask`](Self::ask), and runs `during` while the engines are working. A
    /// question with the same `key` as the one before gets the same answer, and
    /// changes nothing. 0 is no key.
    pub fn ask_once(
        &mut self,
        key: u64,
        request: &[u8],
        during: impl FnOnce(),
    ) -> Result<Vec<u8>, Lost> {
        let answer = self.ask_sealed(key, seal(key, request), request, during)?;
        // The seal was made here, so only damaged engines could refuse it.
        answer.map(|answer| answer.reply).ok_or(Lost::NoMajority)
    }

    /// Like [`ask_once`](Self::ask_once), for a question that was sealed by whoever
    /// asked it, and an answer that this supervisor need not be trusted with. `None`
    /// if the question does not match its seal; then nothing was done.
    pub(crate) fn ask_sealed(
        &mut self,
        key: u64,
        seal: u64,
        request: &[u8],
        during: impl FnOnce(),
    ) -> Result<Option<Proven>, Lost> {
        self.still_here()?;
        let request = &[&key.to_le_bytes(), seal.to_le_bytes().as_slice(), request].concat();
        let first = self.vote(request, during);
        // A crew of one has nobody to learn from.
        if first.is_ok() || self.engines.len() == 1 {
            return first.or_else(|lost| self.lose(lost));
        }
        let again = self.rewind().and_then(|()| self.vote(request, || {}));
        again.or_else(|lost| self.lose(lost))
    }

    fn vote(&mut self, request: &[u8], during: impl FnOnce()) -> Result<Option<Proven>, Lost> {
        self.order_all(protocol::ASK, request);
        during();
        let answers =
            self.collect(protocol::ASK, self.launcher.patience, |a| majority(a, vote).is_some());
        // If the vote fails, nobody is dismissed yet: anyone may still know the
        // state before it.
        let Some(winner) = majority(&answers, vote).map(|answer| vote(answer)) else {
            return Err(Lost::NoMajority);
        };
        let reply = match winner.split_first_chunk::<9>() {
            Some(([protocol::REPLIED, state @ ..], reply)) => {
                // Noted before anybody hears the reply, so that no later supervisor
                // goes back to before it.
                self.agree(u64::from_le_bytes(*state));
                reply.to_vec()
            }
            Some(([protocol::REFUSED, ..], _)) => return Ok(None),
            Some(([protocol::CRASHED, ..], reason)) => {
                return Err(Lost::Stopped(String::from_utf8_lossy(reason).into()));
            }
            _ => return Err(Lost::NoMajority),
        };
        let mut proofs = Vec::new();
        for (place, answer) in answers.iter().enumerate() {
            if let Some(Ok(answer)) = answer
                && vote(answer) == winner
                && let Some(proof) = answer.last_chunk()
                && proofs.len() < NEEDED
            {
                proofs.push((place, u64::from_le_bytes(*proof)));
            }
        }
        self.dismiss_unless(protocol::ASK, &answers, |answer| vote(answer) == winner);
        Ok(Some(Proven { reply, proofs }))
    }

    /// Takes the last request back: everyone starts again from the state before
    /// it, which any single engine can supply. One that never got to answer is
    /// still in that state.
    fn rewind(&mut self) -> Result<(), Lost> {
        let state = self.ask_agreed(protocol::BEFORE);
        let state = state.or_else(|| self.ask_agreed(protocol::STATE)).ok_or(Lost::NoMajority)?;
        for i in 0..self.engines.len() {
            self.dismiss(i, Cause::Rewound);
        }
        self.refill(&state);
        Ok(())
    }

    /// Fills empty places with new engines that continue from the state the
    /// others agree on.
    pub fn heal(&mut self) -> Result<(), Lost> {
        self.still_here()?;
        if self.gone.iter().any(Option::is_some) {
            let state = self.agreed_state()?;
            self.refill(&state);
        }
        Ok(())
    }

    /// Replaces an engine that seems fine. Damage that has not shown itself yet
    /// disappears with the old process. Asking everyone for the state also finds
    /// out in good time who could not hand it over in an emergency.
    pub fn renew(&mut self, engine: usize) -> Result<(), Lost> {
        self.still_here()?;
        let state = self.agreed_state()?;
        self.dismiss(engine, Cause::Renewed);
        self.refill(&state);
        Ok(())
    }

    /// The engines replaced since the last call.
    pub fn take_replaced(&mut self) -> Vec<Replaced> {
        std::mem::take(&mut self.replaced)
    }

    /// The state everyone agreed on, from whoever has it. Engines that cannot
    /// supply it are dismissed.
    fn agreed_state(&mut self) -> Result<Vec<u8>, Lost> {
        let answers = self.ask_state(protocol::STATE);
        let Some(state) = self.find_agreed(&answers) else { return self.lose(Lost::NoMajority) };
        self.dismiss_unless(protocol::STATE, &answers, |theirs| *theirs == state);
        Ok(state)
    }

    fn ask_agreed(&mut self, which: u8) -> Option<Vec<u8>> {
        let answers = self.ask_state(which);
        self.find_agreed(&answers)
    }

    fn ask_state(&mut self, which: u8) -> Vec<Answer> {
        self.order_all(which, &[]);
        let agreed = self.agreed;
        self.collect(which, self.launcher.patience, |answers| {
            answers.iter().flatten().flatten().any(|state| fingerprint(state) == Some(agreed))
        })
    }

    fn find_agreed(&self, answers: &[Answer]) -> Option<Vec<u8>> {
        let agreed = Some(self.agreed);
        answers.iter().flatten().flatten().find(|state| fingerprint(state) == agreed).cloned()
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
        for (engine, gone) in self.engines.iter_mut().zip(&self.gone) {
            if let (Some(engine), None) = (engine, gone) {
                // A failure shows up again when there is nothing to read.
                let _ = engine.send(kind, self.number, body);
            }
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

    fn dismiss_unless(&mut self, asked: u8, answers: &[Answer], right: impl Fn(&Vec<u8>) -> bool) {
        for (i, answer) in answers.iter().enumerate() {
            let cause = match answer {
                Some(Ok(answer)) if right(answer) => continue,
                Some(Ok(answer))
                    if asked == protocol::ASK && answer.first() == Some(&protocol::CRASHED) =>
                {
                    Cause::GaveUp
                }
                Some(Ok(_)) => Cause::Outvoted,
                Some(Err(cause)) => *cause,
                None => Cause::Silent,
            };
            self.dismiss(i, cause);
        }
    }

    fn dismiss(&mut self, engine: usize, cause: Cause) {
        self.gone[engine].get_or_insert((cause, Instant::now()));
    }

    /// If an engine does not start the others carry on, and the next call of
    /// [`heal`](Self::heal) tries again.
    fn refill(&mut self, state: &[u8]) {
        for i in 0..self.engines.len() {
            let Some((cause, since)) = self.gone[i] else { continue };
            if let Ok(new) = self.start(i, state) {
                self.replaced.push(Replaced { engine: i, cause, took: since.elapsed() });
                self.replace(i, new);
            }
        }
    }

    fn start(&self, engine: usize, state: &[u8]) -> io::Result<Engine> {
        Engine::start(&self.launcher, &self.folder, self.owner, engine, state, self.agreed)
    }

    fn replace(&mut self, engine: usize, new: Engine) {
        self.gone[engine] = None;
        if let Some(old) = self.engines[engine].replace(new) {
            self.end(old);
        }
    }

    fn end(&self, engine: Engine) {
        if !self.owner {
            // Only the outside may do that. This process may be damaged, and wrong
            // about which engine is the good one.
            return;
        }
        if let Some(mut child) = engine.child {
            let _ = child.kill();
            let _ = child.wait();
        }
        nest::forget(&self.folder, &engine.name);
    }
}

impl Drop for Crew {
    fn drop(&mut self) {
        if self.owner {
            for engine in std::mem::take(&mut self.engines).into_iter().flatten() {
                self.end(engine);
            }
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

/// What must be the same in the answers of all engines: everything but the proof.
fn vote(answer: &[u8]) -> &[u8] {
    answer.split_last_chunk::<8>().map_or(answer, |(vote, _)| vote)
}

/// The answer that more than half of all engines gave, going by the `part` of it
/// that counts.
fn majority(answers: &[Answer], part: fn(&[u8]) -> &[u8]) -> Option<&Vec<u8>> {
    let given = || answers.iter().flatten().flatten();
    given().find(|a| given().filter(|b| part(a) == part(b)).count() > answers.len() / 2)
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
            assert_eq!(majority(&answers, |all| all), Some(&one), "{answers:?}");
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
            assert_eq!(majority(&answers, |all| all), None, "{answers:?}");
        }
    }
}
