//! Flips random bits anywhere in the writable memory of the process that calls
//! it: stacks, heap, the allocator's own records, and library data.
//!
//! Only pages the process has really written count as targets. A process also
//! reserves large areas it never touches, and shots at those would do nothing
//! except make the survivor look tough.
//!
//! Memory shared with other processes is never a target, so the damage stays
//! inside the caller.

use std::ops::Range;
use std::sync::atomic::{AtomicU8, Ordering};
use sts_core::Rng;

mod quiet;
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
mod system;

pub use quiet::die_quietly;

/// The pages of this process that can be hit, as address ranges.
pub fn targets() -> std::io::Result<Vec<Range<usize>>> {
    let mut pages = system::written_pages()?;
    pages.sort_by_key(|r| r.start);
    // Join neighbours, so the list stays short.
    let mut joined: Vec<Range<usize>> = Vec::new();
    for page in pages {
        match joined.last_mut() {
            Some(last) if last.end == page.start => last.end = page.end,
            _ => joined.push(page),
        }
    }
    Ok(joined)
}

/// Flips `count` random bits in `targets`.
///
/// # Safety
///
/// Afterwards nothing in this process can be relied on, including the code that
/// called this. Only call it in a process whose death is expected, and whose
/// output is checked by someone else.
pub unsafe fn flip(targets: &[Range<usize>], count: u32, rng: &mut Rng) {
    let total: usize = targets.iter().map(|r| r.len()).sum();
    if total == 0 {
        return;
    }
    for _ in 0..count {
        let shot = rng.below(total as u64 * 8);
        let mut offset = (shot / 8) as usize;
        for range in targets {
            if offset < range.len() {
                // SAFETY: the page was mapped and writable a moment ago. The
                // flip itself is atomic, so it never loses another thread's
                // write; what it breaks is covered by this function's contract.
                let byte = unsafe { AtomicU8::from_ptr((range.start + offset) as *mut u8) };
                byte.fetch_xor(1 << (shot % 8), Ordering::Relaxed);
                break;
            }
            offset -= range.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_stack_and_the_heap_but_not_constants() {
        static CONSTANT: [u8; 4096] = [1; 4096];
        let on_stack = std::hint::black_box([7u8; 64]);
        let on_heap = std::hint::black_box(vec![7u8; 100_000]);
        let targets = targets().unwrap();
        let hit = |address: usize| targets.iter().any(|r| r.contains(&address));
        assert!(hit(on_stack.as_ptr() as usize), "stack");
        assert!(hit(on_heap.as_ptr() as usize + 50_000), "heap");
        assert!(!hit(CONSTANT.as_ptr() as usize), "constants are read-only");
        assert!(!hit(finds_the_stack_and_the_heap_but_not_constants as fn() as usize), "code");
    }

    #[test]
    fn flips_exactly_the_bits_it_is_asked_to() {
        let buffer = vec![0u8; 1 << 16];
        let start = buffer.as_ptr() as usize;
        let mut rng = Rng::new(1);
        // SAFETY: the only target is this buffer, which holds plain bytes.
        unsafe { flip(std::slice::from_ref(&(start..start + buffer.len())), 100, &mut rng) };
        let ones: u32 = std::hint::black_box(&buffer).iter().map(|b| b.count_ones()).sum();
        assert_eq!(ones, 100);
    }
}
