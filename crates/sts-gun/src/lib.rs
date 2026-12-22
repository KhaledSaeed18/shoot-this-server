//! Flips random bits anywhere in the memory of the process that calls it:
//! stacks, heap, the allocator's own records, library data and, on Linux, the
//! machine code that is running.
//!
//! Only pages the process really uses count as targets. A process also reserves
//! large areas it never touches, and shots at those would do nothing except make
//! the survivor look tough.
//!
//! Memory shared with other processes is never a target, so the damage stays
//! inside the caller. On Linux [`cage`] makes sure of the rest.

use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicU8, Ordering};
use sts_core::Rng;

mod cage;
mod quiet;
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
mod system;

pub use cage::{CAGED, cage, disarm};
pub use quiet::{
    die_quietly, end_group, end_process, forget_children, leave_group, listen_again,
    wait_for_caller, wait_for_group,
};

/// What to aim at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Part {
    /// Every page the process has written.
    Data = 0,
    /// Machine code and constants, from the program and its libraries. macOS does
    /// not let a program change its own code, so there is nothing to hit there.
    Program = 1,
    All = 2,
}

impl Part {
    pub const PROGRAM_CAN_BE_HIT: bool = cfg!(target_os = "linux");

    pub fn from_byte(byte: u8) -> Option<Self> {
        [Part::Data, Part::Program, Part::All].into_iter().find(|&p| p as u8 == byte)
    }
}

pub struct Gun {
    system: system::Access,
    data: Vec<Range<usize>>,
    program: Vec<Range<usize>>,
}

impl Gun {
    /// Opens what it needs from the system, so that it still works in a
    /// [`cage`].
    pub fn new() -> io::Result<Self> {
        Ok(Gun { system: system::Access::new()?, data: Vec::new(), program: Vec::new() })
    }

    /// Finds everything that can be hit right now.
    pub fn aim(&mut self) -> io::Result<()> {
        let pages = self.system.pages()?;
        self.data = join(pages.data);
        self.program = join(pages.program);
        Ok(())
    }

    /// The addresses found by the last [`aim`](Self::aim).
    pub fn targets(&self, part: Part) -> impl Iterator<Item = &Range<usize>> {
        let data = self.data.iter().filter(move |_| part != Part::Program);
        data.chain(self.program.iter().filter(move |_| part != Part::Data))
    }

    /// Flips `count` random bits.
    ///
    /// # Safety
    ///
    /// Afterwards nothing in this process can be relied on, including the code
    /// that called this. Only call it in a process whose death is expected, and
    /// whose output is checked by someone else.
    pub unsafe fn fire(&self, part: Part, count: u32, rng: &mut Rng) {
        let total: usize = self.targets(part).map(ExactSizeIterator::len).sum();
        if total == 0 {
            return;
        }
        let first_program = self.targets(part).count() - self.targets(Part::Program).count();
        let first_program = if part == Part::Data { usize::MAX } else { first_program };
        for _ in 0..count {
            let shot = rng.below(total as u64 * 8);
            let (mut offset, mask) = ((shot / 8) as usize, 1 << (shot % 8));
            for (i, range) in self.targets(part).enumerate() {
                if offset < range.len() {
                    let address = range.start + offset;
                    if i >= first_program {
                        self.system.flip_program(address, mask);
                    } else {
                        // SAFETY: the page was mapped and writable a moment ago.
                        // The flip itself is atomic, so it never loses another
                        // thread's write; what it breaks is covered by this
                        // function's contract.
                        let byte = unsafe { AtomicU8::from_ptr(address as *mut u8) };
                        byte.fetch_xor(mask, Ordering::Relaxed);
                    }
                    break;
                }
                offset -= range.len();
            }
        }
    }
}

/// Pages found by the system-specific half.
#[derive(Default)]
struct Pages {
    data: Vec<Range<usize>>,
    program: Vec<Range<usize>>,
}

/// Joins neighbours, so that the lists stay short.
fn join(mut pages: Vec<Range<usize>>) -> Vec<Range<usize>> {
    pages.sort_by_key(|r| r.start);
    let mut joined: Vec<Range<usize>> = Vec::new();
    for page in pages {
        match joined.last_mut() {
            Some(last) if last.end == page.start => last.end = page.end,
            _ => joined.push(page),
        }
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    static CONSTANT: [u8; 4096] = [1; 4096];

    fn aimed() -> Gun {
        let mut gun = Gun::new().unwrap();
        gun.aim().unwrap();
        gun
    }

    fn hits(gun: &Gun, part: Part, address: usize) -> bool {
        gun.targets(part).any(|r| r.contains(&address))
    }

    #[test]
    fn finds_the_stack_and_the_heap() {
        let on_stack = std::hint::black_box([7u8; 64]);
        let on_heap = std::hint::black_box(vec![7u8; 100_000]);
        let gun = aimed();
        for part in [Part::Data, Part::All] {
            assert!(hits(&gun, part, on_stack.as_ptr() as usize), "stack");
            assert!(hits(&gun, part, on_heap.as_ptr() as usize + 50_000), "heap");
        }
        assert!(!hits(&gun, Part::Program, on_stack.as_ptr() as usize));
    }

    #[test]
    fn code_and_constants_are_program_and_not_data() {
        assert_eq!(std::hint::black_box(&CONSTANT)[9], 1);
        let gun = aimed();
        let code = aimed as fn() -> Gun as usize;
        for address in [code, CONSTANT.as_ptr() as usize + 9] {
            assert!(!hits(&gun, Part::Data, address));
            assert_eq!(hits(&gun, Part::Program, address), Part::PROGRAM_CAN_BE_HIT);
            assert_eq!(hits(&gun, Part::All, address), Part::PROGRAM_CAN_BE_HIT);
        }
    }

    #[test]
    fn flips_exactly_the_bits_it_is_asked_to() {
        let buffer = vec![0u8; 1 << 16];
        let start = buffer.as_ptr() as usize;
        let mut gun = Gun::new().unwrap();
        gun.data.push(start..start + buffer.len());
        // SAFETY: the only target is this buffer, which holds plain bytes.
        unsafe { gun.fire(Part::All, 100, &mut Rng::new(1)) };
        let ones: u32 = std::hint::black_box(&buffer).iter().map(|b| b.count_ones()).sum();
        assert_eq!(ones, 100);
    }

    /// Changes a function while the program runs, and changes it back.
    #[cfg(target_os = "linux")]
    #[test]
    fn machine_code_can_be_changed() {
        #[inline(never)]
        extern "C" fn victim() -> u32 {
            std::hint::black_box(7)
        }
        let address = victim as extern "C" fn() -> u32 as usize;
        // SAFETY: reads one byte of this program's own code.
        let read = || unsafe { std::ptr::read_volatile(address as *const u8) };
        let (gun, before) = (Gun::new().unwrap(), read());
        gun.system.flip_program(address, 1);
        assert_eq!(read(), before ^ 1);
        gun.system.flip_program(address, 1);
        assert_eq!(read(), before);
        assert_eq!(victim(), 7);
    }
}
