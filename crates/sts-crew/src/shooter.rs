//! Hurts the processes of a server on purpose, from outside. The supervisor knows
//! nothing about this.

use crate::nest;
use crate::protocol;
use std::collections::{HashMap, HashSet};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;
use sts_core::Rng;
use sts_gun::Part;

/// The supervisor's files in the folder start with this.
pub(crate) const SUPERVISOR: &str = "supervisor";
/// Finding all targets, or hitting thousands, takes a while on a busy computer.
const LONG: Duration = Duration::from_millis(500);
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
    number: u32,
    /// Engines that did not react. Damage can reach the gun too, and there is no
    /// point in waiting for it again and again.
    deaf: HashSet<String>,
}

impl Shooter {
    pub(crate) fn new(folder: &Path) -> Self {
        Shooter { folder: folder.into(), lines: HashMap::new(), number: 0, deaf: HashSet::new() }
    }

    /// Finds everything in a process that can be hit, so that [`fire`](Self::fire)
    /// lands at once. False if the process does not react.
    pub fn aim(&mut self, target: Target) -> bool {
        self.order(target, protocol::AIM, &[], true).is_some()
    }

    /// Flips `count` random bits anywhere in that part of a process, while it goes on
    /// working. Waits until all of it has landed or the gun is destroyed by its own
    /// shots. Otherwise a quick server could answer many requests before the damage is
    /// done, and look tougher than it is.
    ///
    /// An engine whose gun was broken by an earlier hit could never be hit again, so it
    /// is ended instead.
    pub fn fire(&mut self, target: Target, part: Part, seed: u64, count: u32) {
        if let Target::Engine(engine) = target
            && self.is_deaf(engine)
        {
            return self.kill(engine);
        }
        let said = self.order(target, protocol::FIRE, &shots(part, seed, count), true);
        // A broken gun may also say that it fired without doing so.
        if let (Target::Engine(engine), Some(said)) = (target, said)
            && !is_proof(&said, seed, count)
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
        let Some(name) = self.newest(engine) else { return };
        // The number of a process that is gone may already belong to another one.
        if UnixStream::connect(nest::file(&self.folder, &name, "line")).is_ok()
            && let Ok(process) = std::fs::read_to_string(nest::file(&self.folder, &name, "pid"))
        {
            process.parse().map(sts_gun::end_process).unwrap_or_default();
        }
    }

    fn newest(&self, engine: usize) -> Option<String> {
        let engines = nest::engines(&self.folder).ok()?;
        engines.into_iter().rfind(|(place, _)| *place == engine).map(|(_, name)| name)
    }

    fn is_deaf(&self, engine: usize) -> bool {
        self.newest(engine).is_some_and(|name| self.deaf.contains(&name))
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
        let patience = match kind {
            protocol::AIM | protocol::FIRE => LONG,
            _ => PATIENCE,
        };
        self.number = self.number.wrapping_add(1);
        // A line from before may lead to a process that has since restarted, so
        // try once more with a new one.
        let known = self.lines.remove(&name);
        let new = || UnixStream::connect(nest::file(&self.folder, &name, "gun"));
        for line in known.into_iter().map(Ok).chain(std::iter::once_with(new)) {
            let Ok(mut line) = line else { continue };
            let _ = line.set_read_timeout(Some(patience));
            let _ = line.set_write_timeout(Some(patience));
            if protocol::write(&mut line, kind, self.number, body).is_err() {
                continue;
            }
            let answer = if answers { answer(&mut line, self.number) } else { Some(Vec::new()) };
            if let Some(answer) = answer {
                self.lines.insert(name, line);
                return Some(answer);
            }
            if kind == protocol::FIRE {
                // It was hit. Trying again would hit whoever took its place.
                break;
            }
        }
        if target != Target::Supervisor {
            self.deaf.insert(name);
        }
        None
    }
}

fn shots(part: Part, seed: u64, count: u32) -> Vec<u8> {
    [seed.to_le_bytes().as_slice(), &count.to_le_bytes(), &[part as u8]].concat()
}

/// Whether these are the random numbers of somebody who fired all shots.
fn is_proof(said: &[u8], seed: u64, count: u32) -> bool {
    let ([bits, next], []) = said.as_chunks::<8>() else { return false };
    let bits = u64::from_le_bytes(*bits);
    let mut rng = Rng::new(seed);
    bits > 0 && {
        (0..count).for_each(|_| _ = rng.below(bits));
        rng.next_u64() == u64::from_le_bytes(*next)
    }
}

/// Skips answers to earlier orders, which nobody waited for.
fn answer(line: &mut UnixStream, number: u32) -> Option<Vec<u8>> {
    loop {
        let answer = protocol::read(line).ok()?;
        if answer.number == number {
            return Some(answer.body);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_who_fired_all_shots_can_prove_it() {
        let said = |bits: u64, fired: u32| {
            let mut rng = Rng::new(7);
            (0..fired).for_each(|_| _ = rng.below(bits.max(1)));
            [bits.to_le_bytes(), rng.next_u64().to_le_bytes()].concat()
        };
        assert!(is_proof(&said(8_000, 100), 7, 100));
        for lie in [said(8_000, 0), said(8_000, 99), said(0, 100), vec![], vec![0; 16]] {
            assert!(!is_proof(&lie, 7, 100));
        }
    }
}
