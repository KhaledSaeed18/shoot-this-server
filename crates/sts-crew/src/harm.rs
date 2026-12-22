//! Ways to hurt an engine on purpose. Experiments and the live range use these;
//! the supervisor never does.

use crate::protocol;
use crate::supervisor::Crew;
use sts_gun::Part;

impl Crew {
    /// Flips bits in one engine's arena, as [`Memory::flip`](sts_core::Memory::flip)
    /// counts them.
    pub fn flip(&mut self, engine: usize, bits: &[u32]) {
        let body: Vec<u8> = bits.iter().flat_map(|b| b.to_le_bytes()).collect();
        self.order(engine, protocol::FLIP, &body);
    }

    /// Finds everything in one engine's process that can be hit. Do this before
    /// [`fire`](Self::fire) and not while a request is running.
    pub fn aim(&mut self, engine: usize) {
        self.order(engine, protocol::AIM, &[]);
        self.wait_for(engine, protocol::AIM);
    }

    /// Flips `count` random bits anywhere in that part of one engine's process.
    pub fn fire(&mut self, engine: usize, part: Part, seed: u64, count: u32) {
        let mut body = seed.to_le_bytes().to_vec();
        body.extend(count.to_le_bytes());
        body.push(part as u8);
        self.order(engine, protocol::FIRE, &body);
    }

    /// Makes one engine stop answering without dying.
    pub fn freeze(&mut self, engine: usize) {
        self.order(engine, protocol::FREEZE, &[]);
    }

    /// Ends one engine's process at once, with no chance to react.
    pub fn kill(&mut self, engine: usize) {
        if let Some(engine) = &mut self.engines[engine] {
            let _ = engine.child.kill();
        }
    }

    fn order(&mut self, engine: usize, kind: u8, body: &[u8]) {
        if let Some(engine) = &mut self.engines[engine] {
            let _ = engine.send(kind, 0, body);
        }
    }
}
