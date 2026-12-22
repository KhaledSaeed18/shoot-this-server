//! The folder where the processes of one server can be found.
//!
//! An engine named `2-18f3a…` is in place 2 and has four files there:
//!
//! - `.line`, the socket where it takes orders from a supervisor
//! - `.gun`, the socket where it takes hits
//! - `.pid`, its process number, written by itself before anyone could hurt it
//! - `.note`, the history of its state, written by itself before each answer
//!
//! Names sort by age, so the last one in a place is the one that counts.

use std::fs;
use std::io::{
    self,
    ErrorKind::{ConnectionRefused, NotFound},
};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub fn new_name(place: usize) -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos() as u64);
    // Two engines made in the same instant still get different names.
    format!("{place}-{:016x}", now.wrapping_add(COUNT.fetch_add(1, Ordering::Relaxed)))
}

pub fn file(folder: &Path, name: &str, kind: &str) -> PathBuf {
    folder.join(name).with_extension(kind)
}

/// Held while making a socket or a process. Otherwise a process could inherit
/// somebody else's line in the instant before that line is marked private.
pub fn one_at_a_time() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every engine in the folder, as place and name, oldest first. A folder that
/// cannot be read is not the same as an empty one.
pub fn engines(folder: &Path) -> io::Result<Vec<(usize, String)>> {
    let mut found: Vec<_> = fs::read_dir(folder)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let name = name.strip_suffix(".line")?;
            Some((name.split_once('-')?.0.parse().ok()?, name.to_string()))
        })
        .collect();
    found.sort();
    Ok(found)
}

/// What the outside can find out about an engine without asking it anything.
enum Look {
    /// It takes calls, and noted this history.
    Alive(u64),
    Gone,
    /// The system is short of something. That says nothing about the engine.
    Unknown,
}

fn look(folder: &Path, name: &str) -> Look {
    let known = |e: &io::Error| matches!(e.kind(), ConnectionRefused | NotFound);
    match UnixStream::connect(file(folder, name, "line")) {
        Ok(_) => {}
        Err(e) if known(&e) => return Look::Gone,
        Err(_) => return Look::Unknown,
    }
    match fs::read(file(folder, name, "note")) {
        Ok(note) => Look::Alive(note.try_into().map_or(0, u64::from_le_bytes)),
        // It has only just begun.
        Err(e) if known(&e) => Look::Alive(0),
        Err(_) => Look::Unknown,
    }
}

/// Keeps one engine in each place, and ends all others. To stay it must be alive and
/// have one of the `histories`; no other could be of any use. If there are several,
/// the youngest stays. Returns false if certainly none is left.
///
/// Only for a caller that is never shot at, while there is no supervisor. An engine may
/// depend on a damaged supervisor in ways that nobody would think of, and then this
/// would keep the wrong one.
///
/// `seen` holds all engines from the last time, oldest first. Names contain the time,
/// but a supervisor with a damaged clock may have made them up.
pub fn sweep(folder: &Path, seen: &mut Vec<String>, histories: &[u64]) -> bool {
    let Ok(engines) = engines(folder) else { return true };
    seen.retain(|old| engines.iter().any(|(_, name)| name == old));
    let new: Vec<_> = engines.iter().filter(|(_, name)| !seen.contains(name)).collect();
    seen.extend(new.into_iter().map(|(_, name)| name.clone()));
    let mut left = false;
    let mut taken = Vec::new();
    for name in seen.iter().rev() {
        let place = engines.iter().find(|(_, other)| other == name).map(|(place, _)| place);
        let alive = match look(folder, name) {
            Look::Unknown => {
                left = true;
                continue;
            }
            Look::Alive(history) if histories.contains(&history) && !taken.contains(&place) => {
                left = true;
                taken.push(place);
                continue;
            }
            Look::Alive(_) => true,
            Look::Gone => false,
        };
        // A process that still takes calls exists, so its number is still its own.
        if alive && let Ok(process) = fs::read_to_string(file(folder, name, "pid")) {
            process.parse().map(sts_gun::end_process).unwrap_or_default();
        }
        forget(folder, name);
    }
    left
}

pub fn forget(folder: &Path, name: &str) {
    for kind in ["line", "gun", "pid", "note"] {
        let _ = fs::remove_file(file(folder, name, kind));
    }
}

/// A new, private folder.
pub fn create() -> io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    // Short, because the path of a socket may have only about 100 letters.
    let mut count = 0;
    loop {
        let folder = std::env::temp_dir().join(format!("sts-{}-{count}", std::process::id()));
        match fs::DirBuilder::new().mode(0o700).create(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => count += 1,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    /// Something that takes calls like an engine, until it is dropped.
    fn engine(folder: &Path, name: &str, history: u64) -> UnixListener {
        fs::write(file(folder, name, "note"), history.to_le_bytes()).unwrap();
        UnixListener::bind(file(folder, name, "line")).unwrap()
    }

    fn names(folder: &Path) -> Vec<String> {
        engines(folder).unwrap().into_iter().map(|(_, name)| name).collect()
    }

    #[test]
    fn engines_are_listed_by_place_and_age() {
        let folder = create().unwrap();
        let (old, other, new) = (new_name(1), new_name(0), new_name(1));
        for name in [&new, &old, &other] {
            // The file stays when the process that listens on it is gone.
            drop(engine(&folder, name, 5));
        }
        assert_eq!(engines(&folder).unwrap(), [(0, other), (1, old), (1, new)]);
        assert!(!sweep(&folder, &mut Vec::new(), &[5]));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0, "nobody was alive");
        fs::remove_dir(&folder).unwrap();
        assert!(engines(&folder).is_err());
        assert!(sweep(&folder, &mut Vec::new(), &[5]), "nobody knows");
    }

    #[test]
    fn a_living_engine_is_never_ended_for_a_useless_one() {
        let folder = create().unwrap();
        let mut seen = Vec::new();
        let good = "1-5000000000000000";
        let line = engine(&folder, good, 5);
        // Younger ones: dead, with nothing loaded, and with another history.
        drop(engine(&folder, "1-6000000000000000", 5));
        let _empty = engine(&folder, "1-7000000000000000", 0);
        let _other = engine(&folder, "1-8000000000000000", 4);
        assert!(sweep(&folder, &mut seen, &[5, 6]));
        assert_eq!(names(&folder), [good]);
        // One in another place is no reason either.
        let second = engine(&folder, "2-6000000000000000", 6);
        assert!(sweep(&folder, &mut seen, &[5, 6]));
        assert_eq!(names(&folder), [good, "2-6000000000000000"]);
        drop((line, second));
        assert!(!sweep(&folder, &mut seen, &[5, 6]));
        assert_eq!(names(&folder), [""; 0]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_youngest_stays_even_if_its_name_looks_old() {
        let folder = create().unwrap();
        let mut seen = Vec::new();
        let mut lines = Vec::new();
        for name in ["0-5000000000000000", "0-1000000000000000", "0-9000000000000000"] {
            lines.push(engine(&folder, name, 5));
            assert!(sweep(&folder, &mut seen, &[5]));
            assert_eq!(names(&folder), [name]);
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
