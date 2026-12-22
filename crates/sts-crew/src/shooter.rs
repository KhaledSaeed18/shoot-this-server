//! Hurts the processes of a server on purpose, from outside. The supervisor knows
//! nothing about this.

use crate::nest;
use crate::protocol;
use std::collections::{HashMap, HashSet};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;
use sts_gun::Part;

/// The supervisor's files in the folder start with this.
pub(crate) const SUPERVISOR: &str = "supervisor";
/// Finding all targets takes a while on a busy computer.
const AIMING: Duration = Duration::from_millis(500);
const PATIENCE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The engine that is in this place now.
    Engine(usize),
    Supervisor,
}

pub struct Shooter {
    folder: PathBuf,
    lines: HashMap<String, UnixStream>,
    /// Engines that did not react. Damage can reach the gun too, and there is no
    /// point in waiting for it again and again.
    deaf: HashSet<String>,
}

impl Shooter {
    pub(crate) fn new(folder: &Path) -> Self {
        Shooter { folder: folder.into(), lines: HashMap::new(), deaf: HashSet::new() }
    }

    /// Finds everything in a process that can be hit, so that [`fire`](Self::fire)
    /// lands at once. False if the process does not react.
    pub fn aim(&mut self, target: Target) -> bool {
        self.order(target, protocol::AIM, &[], true).is_some()
    }

    /// Flips `count` random bits anywhere in that part of a process. An engine whose
    /// gun was destroyed by an earlier hit could never be hit again, so it is ended
    /// instead.
    pub fn fire(&mut self, target: Target, part: Part, seed: u64, count: u32) {
        let body = [seed.to_le_bytes().as_slice(), &count.to_le_bytes(), &[part as u8]].concat();
        let fired = self.order(target, protocol::FIRE, &body, false).is_some();
        if let Target::Engine(engine) = target
            && !fired
        {
            self.kill(engine);
        }
    }

    /// Flips bits in one engine's arena, as [`Memory::flip`](sts_core::Memory::flip)
    /// counts them.
    pub fn flip(&mut self, engine: usize, bits: &[u32]) {
        let body: Vec<u8> = bits.iter().flat_map(|b| b.to_le_bytes()).collect();
        self.order(Target::Engine(engine), protocol::FLIP, &body, true);
    }

    /// Makes a process stop answering without dying.
    pub fn freeze(&mut self, target: Target) {
        self.order(target, protocol::FREEZE, &[], true);
    }

    /// Ends one engine's process at once, with no chance to react.
    pub fn kill(&mut self, engine: usize) {
        let engines = nest::engines(&self.folder).unwrap_or_default();
        let Some((_, name)) = engines.iter().rfind(|(place, _)| *place == engine) else { return };
        if let Ok(process) = std::fs::read_to_string(nest::file(&self.folder, name, "pid")) {
            process.parse().map(sts_gun::end_process).unwrap_or_default();
        }
    }

    /// Everything one engine's arena stores, for drawing.
    pub fn raw(&mut self, engine: usize) -> Option<Vec<u8>> {
        self.order(Target::Engine(engine), protocol::RAW, &[], true)
    }

    fn order(&mut self, target: Target, kind: u8, body: &[u8], answers: bool) -> Option<Vec<u8>> {
        let mut engines = nest::engines(&self.folder).ok()?;
        self.lines.retain(|line, _| line == SUPERVISOR || engines.iter().any(|(_, e)| e == line));
        self.deaf.retain(|deaf| engines.iter().any(|(_, e)| e == deaf));
        let name = match target {
            Target::Supervisor => SUPERVISOR.into(),
            Target::Engine(place) => {
                let newest = engines.iter().rposition(|(p, _)| *p == place)?;
                engines.swap_remove(newest).1
            }
        };
        if self.deaf.contains(&name) {
            return None;
        }
        let patience = if kind == protocol::AIM { AIMING } else { PATIENCE };
        // A line from before may lead to a process that has since restarted, so
        // try once more with a new one.
        let known = self.lines.remove(&name);
        let new = || UnixStream::connect(nest::file(&self.folder, &name, "gun"));
        for line in known.into_iter().map(Ok).chain(std::iter::once_with(new)) {
            let Ok(mut line) = line else { continue };
            let _ = line.set_read_timeout(Some(patience));
            let _ = line.set_write_timeout(Some(patience));
            if protocol::write(&mut line, kind, 0, body).is_err() {
                continue;
            }
            let answer = if answers {
                match protocol::read(&mut line) {
                    Ok(answer) if answer.kind == kind => answer.body,
                    _ => continue,
                }
            } else {
                Vec::new()
            };
            self.lines.insert(name, line);
            return Some(answer);
        }
        if target != Target::Supervisor {
            self.deaf.insert(name);
        }
        None
    }
}
