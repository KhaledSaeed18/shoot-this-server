//! The folder where the processes of one server can be found.
//!
//! An engine named `2-18f3a…` is in place 2 and has three files there:
//!
//! - `.line`, the socket where it takes orders from a supervisor
//! - `.gun`, the socket where it takes hits
//! - `.pid`, its process number, written by itself before anyone could hurt it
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

/// Ends engines that were replaced but did not leave, and forgets those that are
/// gone. `all` ends every engine. Returns false if certainly none is left. Only for a
/// caller that is never shot at, while there is no supervisor.
pub fn sweep(folder: &Path, all: bool) -> bool {
    let mut left = false;
    let Ok(engines) = engines(folder) else { return true };
    for (i, (place, name)) in engines.iter().enumerate() {
        let newest = engines.get(i + 1).is_none_or(|(next, _)| next != place);
        let alive = match UnixStream::connect(file(folder, name, "line")) {
            Ok(_) => true,
            Err(e) if matches!(e.kind(), ConnectionRefused | NotFound) => false,
            // The system is short of something. That says nothing about the engine.
            Err(_) => {
                left = true;
                continue;
            }
        };
        if alive && newest && !all {
            left = true;
            continue;
        }
        // A process that still takes calls exists, so its number is still its own.
        if alive && let Ok(process) = fs::read_to_string(file(folder, name, "pid")) {
            process.parse().map(sts_gun::end_process).unwrap_or_default();
        }
        forget(folder, name);
    }
    left
}

pub fn forget(folder: &Path, name: &str) {
    for kind in ["line", "gun", "pid"] {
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

    #[test]
    fn engines_are_listed_by_place_and_age() {
        let folder = create().unwrap();
        let (old, other, new) = (new_name(1), new_name(0), new_name(1));
        for name in [&new, &old, &other] {
            // The file stays when the process that listens on it is gone.
            drop(UnixListener::bind(file(&folder, name, "line")).unwrap());
            fs::write(file(&folder, name, "gun"), "").unwrap();
        }
        assert_eq!(engines(&folder).unwrap(), [(0, other), (1, old), (1, new)]);
        let alive = new_name(2);
        let line = UnixListener::bind(file(&folder, &alive, "line")).unwrap();
        assert!(sweep(&folder, false));
        assert_eq!(engines(&folder).unwrap(), [(2, alive)]);
        drop(line);
        assert!(!sweep(&folder, false));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0, "nobody was alive");
        fs::remove_dir(&folder).unwrap();
        assert!(engines(&folder).is_err());
        assert!(sweep(&folder, false), "nobody knows");
    }
}
