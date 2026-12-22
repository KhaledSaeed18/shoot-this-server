//! The only part that must be trusted. It holds the port, starts a supervisor, and
//! starts another when that one ends, hangs, or brings an answer that two engines
//! do not vouch for. It does not know what a right answer is.

use crate::nest;
use crate::proof::{check, seal};
use crate::serve::{DONE, ENGINES, NEW, READY, SUPERVISOR};
use crate::shooter::{self, Shooter};
use crate::supervisor::{Cause, Replaced};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A supervisor that says nothing for this long is replaced.
const PATIENCE: Duration = Duration::from_secs(1);
/// The very first start may have to wait for a busy computer.
const STARTING: Duration = Duration::from_secs(20);
/// After this many supervisors in a row without one good answer, and this much time,
/// the engines are beyond help. Ending them loses the memory for good, so there is no
/// hurry.
const TRIES: u32 = 4;
const GIVE_UP: Duration = Duration::from_secs(1);
/// Enough for the engines to be given up, and a new server to start.
const ENOUGH: Duration = Duration::from_secs(10);
/// Before the next try, so that a hopeless case does not use the whole computer.
const PAUSE: Duration = Duration::from_millis(20);
/// More than any honest answer, and more than a supervisor has to tell in its life.
const LONGEST: usize = 64 * 1024;

/// What the supervisor told. It may be damaged, so none of this is certain.
#[derive(Clone, Copy, Debug)]
pub enum Report {
    /// It started a server that remembers nothing.
    New,
    Replaced(Replaced),
    /// A supervisor ended before its time, and this long after that another was
    /// ready.
    Restarted(Duration),
}

/// Not even a completely new server answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone;

/// A server on a real port, of which every process may be destroyed.
///
/// Somebody must [`ask`](Self::ask) from time to time. That is what finds out that
/// a supervisor hangs.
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
    stop: bool,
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
        // Every server is new once. After this, the news means that it forgot
        // everything.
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
            let asked = lock(&self.now).count;
            let answer = call(self.address, &sent).ok().and_then(|answer| check(seal, &answer));
            let mut now = lock(&self.now);
            if let Some(answer) = answer {
                // Whoever brought it, the engines are alive and well.
                now.useful = true;
                return Ok(answer);
            }
            // Unless it was replaced in the meantime.
            if now.count == asked
                && let Some(supervisor) = &mut now.supervisor
            {
                let _ = supervisor.kill();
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
            if let Some(supervisor) = &mut now.supervisor {
                let _ = supervisor.kill();
            }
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
        let (mut useless, mut since) = (0, Instant::now());
        let mut broken = None;
        loop {
            let told = {
                let mut now = lock(&self.now);
                if now.stop {
                    return;
                }
                now.count += 1;
                now.useful = false;
                now.ready = false;
                now.supervisor = self.launch().ok();
                now.supervisor.as_mut().and_then(|s| s.stderr.take())
            };
            let planned = self.listen(told, &mut broken);
            let useful = {
                let mut now = lock(&self.now);
                if let Some(mut supervisor) = now.supervisor.take() {
                    // It is gone or cannot be heard any more.
                    let _ = supervisor.kill();
                    let _ = supervisor.wait();
                }
                now.useful
            };
            if !planned {
                broken.get_or_insert_with(Instant::now);
            }
            if useful || planned {
                (useless, since) = (0, Instant::now());
            } else {
                useless += 1;
                std::thread::sleep(PAUSE);
            }
            // The supervisor must not end processes itself, so its leftovers are
            // cleared away here.
            let hopeless = useless >= TRIES && since.elapsed() > GIVE_UP;
            nest::sweep(&self.folder, hopeless);
            if hopeless {
                (useless, since) = (0, Instant::now());
            }
        }
    }

    fn launch(&self) -> io::Result<Child> {
        clean(&self.port);
        clean(&self.gun_line);
        let _alone = nest::one_at_a_time();
        Command::new(&self.program)
            .args([SUPERVISOR, &self.memory])
            .arg(&self.folder)
            .env_clear()
            // Kept open here too, so callers wait in line while there is no
            // supervisor, instead of being refused.
            .stdin(Stdio::from(OwnedFd::from(self.port.try_clone()?)))
            .stdout(Stdio::from(OwnedFd::from(self.gun_line.try_clone()?)))
            .stderr(Stdio::piped())
            .spawn()
    }

    /// Passes on what a supervisor tells, until it ends. Returns whether it ended as
    /// planned. `broken` is since when there has been none.
    fn listen(&self, told: Option<ChildStderr>, broken: &mut Option<Instant>) -> bool {
        let mut planned = false;
        // A ruined one may never stop talking. After this much nobody listens any
        // more, and it is replaced.
        let told = told.map(|told| BufReader::new(told.take(LONGEST as u64)).split(b'\n'));
        for line in told.into_iter().flatten() {
            let Ok(line) = line else { break };
            planned |= line == DONE.as_bytes();
            if line == READY.as_bytes() {
                if let Some(since) = broken.take() {
                    let _ = self.say.send(Report::Restarted(since.elapsed()));
                }
                lock(&self.now).ready = true;
            }
            if let Some(report) = understand(&line) {
                let _ = self.say.send(report);
            }
        }
        planned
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
        [NEW] => Some(Report::New),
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
        assert!(matches!(understand(b"new"), Some(Report::New)));
        let Some(Report::Replaced(r)) = understand(b"replaced 2 died 1400") else { panic!() };
        assert_eq!((r.engine, r.cause), (2, Cause::Died));
        for line in [&b"replaced 9 died 1"[..], b"replaced 1 bored 1", b"replaced", b"\xFF", b""] {
            assert!(understand(line).is_none());
        }
    }
}
