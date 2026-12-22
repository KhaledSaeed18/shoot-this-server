//! The trusted side: gives the program one request, runs it until it asks for
//! the next one, and collects what it sent.

use crate::memory::{Memory, Trap};
use crate::site::REQUEST_ROOM;
use crate::vm::{Io, Step, step};

/// No honest request needs this many instructions; past it, the program hangs.
pub const INSTRUCTION_LIMIT: u64 = 100_000;
/// No honest reply is this long.
pub const REPLY_LIMIT: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Reply(Vec<u8>),
    Crash(Trap),
    Hang,
}

/// One request in progress. Holding it separately lets an experiment stop
/// between any two instructions and flip a bit.
pub struct Exchange<'a> {
    request: Option<&'a [u8]>,
    reply: Vec<u8>,
    steps: u64,
}

impl Io for Exchange<'_> {
    fn take_request(&mut self) -> Option<&[u8]> {
        self.request.take()
    }

    fn send(&mut self, byte: u8) -> Result<(), Trap> {
        if self.reply.len() == REPLY_LIMIT {
            return Err(Trap::ReplyTooLong);
        }
        self.reply.push(byte);
        Ok(())
    }
}

impl<'a> Exchange<'a> {
    pub fn new(request: &'a [u8]) -> Self {
        let request = &request[..request.len().min(REQUEST_ROOM)];
        Exchange { request: Some(request), reply: Vec::with_capacity(1024), steps: 0 }
    }

    /// Instructions executed so far.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Runs up to `count` instructions. Returns the outcome once there is one.
    #[inline]
    pub fn run<M: Memory>(&mut self, m: &mut M, count: u64) -> Option<Outcome> {
        for _ in 0..count {
            if self.steps == INSTRUCTION_LIMIT {
                return Some(Outcome::Hang);
            }
            match step(m, self) {
                Ok(Step::Ran) => self.steps += 1,
                Ok(Step::Waiting) => return Some(Outcome::Reply(std::mem::take(&mut self.reply))),
                Err(trap) => return Some(Outcome::Crash(trap)),
            }
        }
        None
    }

    pub fn finish<M: Memory>(&mut self, m: &mut M) -> Outcome {
        self.run(m, u64::MAX).expect("the instruction limit ends every run")
    }
}

/// Answers one request from start to end.
pub fn serve<M: Memory>(m: &mut M, request: &[u8]) -> Outcome {
    Exchange::new(request).finish(m)
}

/// Builds a minimal request for `path`.
pub fn get(path: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: arena\r\n\r\n").into_bytes()
}
