//! A supervisor as a process of its own: a web server on a real port that may be
//! destroyed at any time, together with its engines.
//!
//! It keeps nothing worth saving. The engines hold the state, the outside holds
//! the port, and a new supervisor finds both again. So after a second it simply
//! ends, any damage goes with it, and the outside starts the next one.
//!
//! It never ends another process itself. A flipped bit in a process number would
//! hit somebody else, so that is left to the outside.

use crate::engine::{listen, take_hits};
use crate::proof::attach;
use crate::protocol;
use crate::supervisor::{Crew, Launcher};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsFd;
use std::os::unix::net::UnixListener;
use std::os::unix::process::parent_id;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant, UNIX_EPOCH};
use sts_core::site::SITE;
use sts_gun::Gun;

/// The argument that turns a program into a supervisor. The memory kind of its
/// engines and the folder where to find them follow.
pub const SUPERVISOR: &str = "--sts-supervisor";
pub const ENGINES: usize = 3;
/// What it tells the outside, besides what it replaced: it started a server that
/// remembers nothing; it is about to serve; it ends as planned.
pub const NEW: &str = "new";
pub const READY: &str = "ready";
pub const DONE: &str = "done";
/// It ends because it can do nothing with the engines.
pub const LOST: &str = "lost";
/// How long one supervisor lives, and how often an engine is renewed.
const LIFE: Duration = Duration::from_secs(1);
/// For the engines to agree, and for a client to say what it wants. If this is too
/// short for a very busy computer, engines are replaced for nothing, which does no
/// harm.
const PATIENCE: Duration = Duration::from_millis(300);
const LONGEST_HEAD: usize = 8 * 1024;

/// Set by an experiment to see what a supervisor that hangs does to the server.
static FROZEN: AtomicBool = AtomicBool::new(false);

pub fn run(memory: &str, folder: &Path) -> io::Result<()> {
    let born = Instant::now();
    sts_gun::die_quietly();
    sts_gun::forget_children();
    leave_with_parent();
    // The outside holds these two as well, so callers wait in line while there is
    // no supervisor, instead of being refused.
    let port = TcpListener::from(io::stdin().as_fd().try_clone_to_owned()?);
    let gun_line = UnixListener::from(io::stdout().as_fd().try_clone_to_owned()?);
    let (ready, started) = channel();
    let hits = take_hits(Gun::new()?, |order, back| {
        if order.kind == protocol::FREEZE {
            FROZEN.store(true, Ordering::Relaxed);
            let _ = protocol::write(&mut &*back, order.kind, order.number, &[]);
        }
        true
    });
    listen(gun_line, &Arc::new(AtomicU32::new(0)), ready, hits);
    started.recv().map_err(io::Error::other)?;
    sts_gun::disarm()?;

    let launcher = Launcher {
        program: std::env::current_exe()?,
        memory: memory.into(),
        image: SITE.image.clone(),
        engines: ENGINES,
        patience: PATIENCE,
    };
    let (mut crew, new) = Crew::adopt(launcher, folder).inspect_err(|_| say(LOST))?;
    if new {
        // Said first. If this supervisor dies halfway, the next one may find new
        // engines and take them for old ones.
        say(NEW);
        crew.start_over()?;
    }
    say(READY);
    loop {
        report(&mut crew);
        if born.elapsed() >= LIFE {
            let second = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
            crew.renew(second as usize % ENGINES).map_err(|_| lost())?;
            report(&mut crew);
            say(DONE);
            return Ok(());
        }
        let (client, _) = port.accept()?;
        // An error here means the client left. Its answer is kept, in case it
        // asks again.
        if let Ok(Some(asked)) = question(&client) {
            // If the engines are lost to this supervisor, a new one may still
            // make sense of them. So leave without touching them.
            let answer = crew.ask_sealed(asked.key, asked.seal, &asked.request, || {});
            if let Some(answer) = answer.map_err(|_| lost())? {
                let _ = (&client).write_all(&attach(&answer.reply, &answer.proofs));
            }
        }
        drop(client);
        while FROZEN.load(Ordering::Relaxed) {
            std::thread::park();
        }
        crew.heal().map_err(|_| lost())?;
    }
}

/// Nobody would ever end this process if the outside is gone.
fn leave_with_parent() {
    let parent = parent_id();
    std::thread::spawn(move || {
        while parent_id() == parent {
            std::thread::sleep(LIFE);
        }
        std::process::exit(0);
    });
}

fn lost() -> io::Error {
    say(LOST);
    io::Error::other("the engines do not agree")
}

/// Tells the outside what happened. If nobody listens, nobody needs to know.
fn say(what: &str) {
    let _ = writeln!(io::stderr(), "{what}");
}

fn report(crew: &mut Crew) {
    for r in crew.take_replaced() {
        say(&format!("replaced {} {} {}", r.engine, r.cause.name(), r.took.as_micros()));
    }
}

struct Question {
    /// Lets a client ask again without being counted twice.
    key: u64,
    seal: u64,
    request: Vec<u8>,
}

/// Reads what the client wants. The engines see only the first line.
///
/// A question without key and seal is refused. If this supervisor made them up it
/// could, once damaged, turn one visit into two.
fn question(mut client: &TcpStream) -> io::Result<Option<Question>> {
    client.set_read_timeout(Some(PATIENCE))?;
    client.set_write_timeout(Some(PATIENCE))?;
    let until = Instant::now() + PATIENCE;
    let mut head = Vec::new();
    let mut buffer = [0; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = client.read(&mut buffer)?;
        head.extend_from_slice(&buffer[..n]);
        if n == 0 || head.len() > LONGEST_HEAD || Instant::now() > until {
            return Ok(None);
        }
    }
    let mut lines = head.split(|&b| b == b'\n').map(<[u8]>::trim_ascii);
    let request = [lines.next().unwrap_or_default(), b"\r\n\r\n"].concat();
    let number = |wanted: &str| {
        lines.clone().find_map(|line| {
            let (name, value) = std::str::from_utf8(line).ok()?.split_once(':')?;
            name.eq_ignore_ascii_case(wanted).then(|| value.trim().parse().ok())?
        })
    };
    let (Some(key), Some(seal)) = (number("idempotency-key"), number("seal")) else {
        return Ok(None);
    };
    Ok(Some(Question { key, seal, request }))
}
