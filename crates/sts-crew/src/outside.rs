//! The only part that must be trusted. It holds the port, starts a supervisor, and
//! starts another when that one ends, hangs, or brings an answer that two engines
//! do not vouch for. It does not know what a right answer is.

use crate::nest;
use crate::proof::{check, seal};
use crate::serve::{BEGIN, DONE, ENGINES, GO_ON, LOST, READY, SUPERVISOR, is_silence};
use crate::shooter::{self, Shooter};
use crate::supervisor::{Cause, Replaced};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A supervisor that leaves a question unanswered for this long is replaced.
const PATIENCE: Duration = Duration::from_secs(1);
/// So is one that lives longer than this. They should all end after one second.
const LONGEST_LIFE: Duration = Duration::from_secs(5);
/// The very first start may have to wait for a busy computer.
const STARTING: Duration = Duration::from_secs(20);
/// After this many supervisors that could do nothing with the engines, and this much
/// time, without one good answer, the engines are beyond help. Ending them loses the
/// memory for good, so there is no hurry.
const TRIES: u32 = 4;
const GIVE_UP: Duration = Duration::from_secs(2);
/// If supervisors fail in any other way, the engines are probably fine. After this
/// long without one good answer they are given up as well, for want of a better idea.
const GIVE_UP_ANYWAY: Duration = Duration::from_secs(60);
/// How long to insist on an answer.
const ENOUGH: Duration = Duration::from_secs(10);
/// Before the next try, so that a hopeless case does not use the whole computer.
const PAUSE: Duration = Duration::from_millis(20);
/// More than any honest answer, and more than a supervisor has to tell in its life.
const LONGEST: usize = 64 * 1024;

#[derive(Clone, Copy, Debug)]
pub enum Report {
    /// All engines were lost. A new server starts, and remembers nothing.
    New,
    /// The supervisor told this. It may be damaged, so it is not certain.
    Replaced(Replaced),
    /// A supervisor ended before its time, and this long after that another was
    /// ready.
    Restarted(Duration),
}

/// Not even a completely new server answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone;

/// A server on a real port, of which every process may be destroyed.
pub struct Server {
    folder: PathBuf,
    address: SocketAddr,
    now: Arc<Mutex<Now>>,
    keeper: Option<JoinHandle<()>>,
    reports: Receiver<Report>,
    key: u64,
}

#[derive(Default)]
struct Now {
    supervisor: Option<Child>,
    /// How many there have been.
    count: u64,
    /// Whether this one ever brought a good answer.
    useful: bool,
    /// Whether this one said that it is about to serve.
    ready: bool,
    /// Whether this one said that it can do nothing with the engines.
    lost: bool,
    /// Whether this one was told to end.
    ended: bool,
    stop: bool,
}

impl Now {
    /// Ends the supervisor, and with it any child that it was just making. Such a child
    /// is a copy of a process that may be ruined, and holds everything it held.
    fn end(&mut self) {
        if let Some(supervisor) = &self.supervisor {
            // Its number is still its own, because nobody has waited for it yet.
            sts_gun::end_group(supervisor.id());
            self.ended = true;
        }
    }
}

impl Server {
    /// `program` must begin with [`run_if_asked`](crate::run_if_asked).
    pub fn start(program: &Path, memory: &str, port: TcpListener) -> io::Result<Self> {
        // Engines outlive the supervisor that started them. In a container, where this
        // may be the first process, they then become its children, and stay listed
        // after they end unless it says that it does not care.
        if std::process::id() == 1 {
            sts_gun::forget_children();
        }
        let folder = nest::create()?;
        let gun_line = {
            let _alone = nest::one_at_a_time();
            UnixListener::bind(nest::file(&folder, shooter::SUPERVISOR, "gun"))?
        };
        let address = port.local_addr()?;
        let now = Arc::new(Mutex::new(Now::default()));
        let (say, reports) = channel();
        let keeper = Keeper {
            program: program.into(),
            memory: memory.into(),
            folder: folder.clone(),
            port,
            gun_line,
            now: Arc::clone(&now),
            say,
        };
        let keeper = Some(std::thread::spawn(move || keeper.run()));
        // Keys only have to differ from those of the last few questions.
        let key = std::time::UNIX_EPOCH.elapsed().map_or(1, |d| d.as_micros() as u64);
        let server = Server { folder, address, now, keeper, reports, key };
        let until = Instant::now() + STARTING;
        loop {
            let now = lock(&server.now);
            if now.ready {
                break;
            }
            if now.count > u64::from(3 * TRIES) || Instant::now() > until {
                drop(now);
                return Err(io::Error::other("the server did not start"));
            }
            drop(now);
            std::thread::sleep(Duration::from_millis(1));
        }
        server.reports.try_iter().for_each(drop);
        Ok(server)
    }

    pub const ENGINES: usize = ENGINES;

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Where its processes find each other. Gone when the server is.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn shooter(&self) -> Shooter {
        Shooter::new(&self.folder)
    }

    /// The part of a request that engines get to see: its first line.
    pub fn question(request: &[u8]) -> Vec<u8> {
        let line = request.split(|&b| b == b'\r').next().unwrap_or_default();
        [line, b"\r\n\r\n"].concat()
    }

    /// Asks through the port like any client. Without a proven answer it replaces
    /// the supervisor and asks again with the same key, so that nothing counts
    /// twice.
    pub fn ask(&mut self, request: &[u8]) -> Result<Vec<u8>, Gone> {
        let question = Self::question(request);
        let line = &question[..question.len() - 4];
        self.key += 1;
        let seal = seal(self.key, &question);
        let sent = format!("\r\nIdempotency-Key: {}\r\nSeal: {seal}\r\n\r\n", self.key);
        let sent = [line, sent.as_bytes()].concat();
        let until = Instant::now() + ENOUGH;
        while Instant::now() < until {
            let asked = {
                let now = lock(&self.now);
                // If this one was told to end, the next one gets the question.
                now.count + u64::from(now.ended)
            };
            let answer = call(self.address, &sent).ok().and_then(|answer| check(seal, &answer));
            let mut now = lock(&self.now);
            if let Some(answer) = answer {
                // Whoever brought it, the engines are alive and well.
                now.useful = true;
                return Ok(answer);
            }
            // Unless it was replaced in the meantime.
            if now.count == asked {
                now.end();
            }
        }
        Err(Gone)
    }

    /// What happened since the last call.
    pub fn reports(&mut self) -> Vec<Report> {
        self.reports.try_iter().collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        {
            let mut now = lock(&self.now);
            now.stop = true;
            now.end();
        }
        if let Some(keeper) = self.keeper.take() {
            let _ = keeper.join();
        }
        nest::sweep(&self.folder, true);
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn lock(now: &Mutex<Now>) -> MutexGuard<'_, Now> {
    now.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Makes sure there is always a supervisor.
struct Keeper {
    program: PathBuf,
    memory: String,
    folder: PathBuf,
    port: TcpListener,
    gun_line: UnixListener,
    now: Arc<Mutex<Now>>,
    say: Sender<Report>,
}

impl Keeper {
    fn run(self) {
        // Until the first supervisor of a new server is ready, there is nothing to
        // lose, and half a crew would only confuse the next one.
        let mut new = true;
        let (mut lost, mut failing) = (0, None);
        let mut broken = None;
        loop {
            let told = {
                let mut now = lock(&self.now);
                if now.stop {
                    return;
                }
                let (supervisor, told) = self.launch(if new { BEGIN } else { GO_ON }).unzip();
                *now = Now { supervisor, count: now.count + 1, ..Now::default() };
                told
            };
            let planned = told.is_some_and(|told| self.listen(told, &mut broken));
            let (useful, said_lost) = {
                let mut now = lock(&self.now);
                now.end();
                if let Some(mut supervisor) = now.supervisor.take() {
                    let _ = supervisor.wait();
                }
                new &= !now.ready && !now.useful;
                (now.useful, now.lost)
            };
            if !planned {
                broken.get_or_insert_with(Instant::now);
            }
            if useful || planned {
                (lost, failing) = (0, None);
            } else {
                lost += u32::from(said_lost);
                failing.get_or_insert_with(Instant::now);
                std::thread::sleep(PAUSE);
            }
            let failing_for = failing.map_or(Duration::ZERO, |since| since.elapsed());
            let hopeless = (lost >= TRIES && failing_for > GIVE_UP) || failing_for > GIVE_UP_ANYWAY;
            if hopeless {
                (lost, failing) = (0, None);
            }
            // The supervisor must not end processes itself, so its leftovers are
            // cleared away here.
            let any_left = nest::sweep(&self.folder, hopeless || new);
            if (hopeless || !any_left) && !new {
                new = true;
                let _ = self.say.send(Report::New);
            }
        }
    }

    /// The new supervisor, and the line on which it tells what happens.
    fn launch(&self, task: &str) -> Option<(Child, UnixStream)> {
        clean(&self.port);
        clean(&self.gun_line);
        let _alone = nest::one_at_a_time();
        let (told, tell) = UnixStream::pair().ok()?;
        told.set_read_timeout(Some(PAUSE)).ok()?;
        let supervisor = Command::new(&self.program)
            .args([SUPERVISOR, &self.memory])
            .arg(&self.folder)
            .arg(task)
            .env_clear()
            // Kept open here too, so callers wait in line while there is no
            // supervisor, instead of being refused.
            .stdin(Stdio::from(OwnedFd::from(self.port.try_clone().ok()?)))
            .stdout(Stdio::from(OwnedFd::from(self.gun_line.try_clone().ok()?)))
            .stderr(Stdio::from(OwnedFd::from(tell)))
            .process_group(0)
            .spawn();
        Some((supervisor.ok()?, told))
    }

    /// Passes on what a supervisor tells, until it ends. Returns whether it ended as
    /// planned. `broken` is since when there has been none.
    fn listen(&self, mut told: UnixStream, broken: &mut Option<Instant>) -> bool {
        let born = Instant::now();
        let (mut heard, mut text, mut buffer) = (0, Vec::new(), [0; 1024]);
        // A ruined one may never stop talking. After this much nobody listens any
        // more, and it is replaced.
        while heard < LONGEST && born.elapsed() < LONGEST_LIFE {
            match told.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    heard += n;
                    text.extend_from_slice(&buffer[..n]);
                }
                Err(e) if is_silence(&e) && !lock(&self.now).ended => {}
                Err(_) => break,
            }
            while let Some(end) = text.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = text.drain(..=end).collect();
                match &line[..end] {
                    // Its last word. Somebody else may still hold the line.
                    b if b == DONE.as_bytes() => return true,
                    b if b == READY.as_bytes() => {
                        if let Some(since) = broken.take() {
                            let _ = self.say.send(Report::Restarted(since.elapsed()));
                        }
                        lock(&self.now).ready = true;
                    }
                    b if b == LOST.as_bytes() => lock(&self.now).lost = true,
                    line => {
                        if let Some(report) = understand(line) {
                            let _ = self.say.send(report);
                        }
                    }
                }
            }
        }
        false
    }
}

/// Every supervisor gets the same sockets, and their settings with them. Without this,
/// one that was damaged could leave behind a port on which none of its successors can
/// wait for a caller.
fn clean(socket: &impl AsFd) {
    if let Ok(same) = socket.as_fd().try_clone_to_owned() {
        // These settings are common to all kinds of sockets.
        let same = TcpStream::from(same);
        let _ = same.set_nonblocking(false);
        let _ = same.set_read_timeout(None);
        let _ = same.set_write_timeout(None);
    }
}

/// One question over the network. A supervisor that ends closes the line, so only
/// one that hangs takes the full time.
fn call(address: SocketAddr, question: &[u8]) -> io::Result<Vec<u8>> {
    let mut line = TcpStream::connect_timeout(&address, PATIENCE)?;
    line.set_nodelay(true)?;
    line.write_all(question)?;
    let until = Instant::now() + PATIENCE;
    let mut answer = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || answer.len() > LONGEST {
            return Err(io::ErrorKind::TimedOut.into());
        }
        line.set_read_timeout(Some(left))?;
        match line.read(&mut buffer) {
            Ok(0) => return Ok(answer),
            Ok(n) => answer.extend_from_slice(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

fn understand(line: &[u8]) -> Option<Report> {
    let words: Vec<&str> = std::str::from_utf8(line).ok()?.split(' ').collect();
    match words[..] {
        ["replaced", engine, cause, took] => Some(Report::Replaced(Replaced {
            engine: engine.parse().ok().filter(|&e| e < ENGINES)?,
            cause: Cause::from_name(cause)?,
            took: Duration::from_micros(took.parse().ok()?),
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonsense_reports_are_ignored() {
        let Some(Report::Replaced(r)) = understand(b"replaced 2 died 1400") else { panic!() };
        assert_eq!((r.engine, r.cause), (2, Cause::Died));
        for line in [&b"replaced 9 died 1"[..], b"replaced 1 bored 1", b"replaced", b"\xFF", b""] {
            assert!(understand(line).is_none());
        }
    }
}
