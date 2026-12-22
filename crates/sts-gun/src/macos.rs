//! Finds written pages through the Mach virtual memory calls.
//!
//! Code is not a target here: macOS ends a process as soon as it runs a page of
//! its own code that was changed.

use crate::Pages;
use std::ffi::{c_char, c_int, c_void};
use std::io;
use std::ops::Range;
use std::time::Duration;

const VM_REGION_BASIC_INFO_64: c_int = 9;
const VM_REGION_EXTENDED_INFO: c_int = 13;
const VM_PROT_WRITE: i32 = 2;
const MINCORE_MODIFIED: u8 = 0x4;
const MINCORE_COPIED: u8 = 0x40;
const MINCORE_ANONYMOUS: u8 = 0x80;
/// Copy-on-write, private, and private seen through an alias.
const PRIVATE_SHARE_MODES: [u8; 3] = [1, 2, 6];
const TRULY_SHARED: u8 = 5;
const VM_INHERIT_COPY: i32 = 1;
/// Milliseconds to wait for a region to become private.
const PATIENCE: u32 = 50;

unsafe extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_region(
        task: u32,
        address: *mut u64,
        size: *mut u64,
        flavor: c_int,
        info: *mut i32,
        count: *mut u32,
        object: *mut u32,
    ) -> c_int;
    fn mincore(address: *const c_void, length: usize, pages: *mut c_char) -> c_int;
    fn getpagesize() -> c_int;
}

/// Both kinds of answer fit in nine 32-bit numbers.
fn region(address: &mut u64, size: &mut u64, flavor: c_int) -> Option<[i32; 9]> {
    let (mut info, mut count, mut object) = ([0i32; 9], 9u32, 0u32);
    // SAFETY: every pointer is valid for the call, and `count` tells the kernel
    // how much room `info` has.
    let result = unsafe {
        let task = mach_task_self_;
        mach_vm_region(task, address, size, flavor, info.as_mut_ptr(), &mut count, &mut object)
    };
    (result == 0).then_some(info)
}

pub struct Access;

impl Access {
    pub fn new() -> io::Result<Self> {
        Ok(Access)
    }

    pub fn pages(&self) -> io::Result<Pages> {
        Ok(Pages { data: written_pages()?, ..Pages::default() })
    }

    pub fn flip_program(&self, _address: usize, _mask: u8) {
        unreachable!("there are no such targets on macOS")
    }
}

fn written_pages() -> io::Result<Vec<Range<usize>>> {
    // SAFETY: takes no arguments and cannot fail.
    let page = unsafe { getpagesize() } as usize;
    let mut found = Vec::new();
    let mut address = 0u64;
    loop {
        let mut size = 0u64;
        let Some(basic) = region(&mut address, &mut size, VM_REGION_BASIC_INFO_64) else {
            break;
        };
        let writable = basic[0] & VM_PROT_WRITE != 0;
        if writable && is_private(address, size, basic[2]) {
            collect(address as usize..(address + size) as usize, page, &mut found)?;
        }
        address += size;
    }
    Ok(found)
}

/// Whether nobody outside this process can see the region.
fn is_private(address: u64, size: u64, inheritance: i32) -> bool {
    for _ in 0..PATIENCE {
        let (mut same, mut same_size) = (address, size);
        let extended = region(&mut same, &mut same_size, VM_REGION_EXTENDED_INFO);
        let Some(info) = extended.filter(|_| same == address) else { return false };
        let share_mode = info[7].to_le_bytes()[3];
        if PRIVATE_SHARE_MODES.contains(&share_mode) {
            return true;
        }
        if share_mode != TRULY_SHARED || inheritance != VM_INHERIT_COPY {
            return false;
        }
        // The kernel goes by how many users the memory has. While another thread is
        // in the middle of touching it for the first time, it counts one too many.
        // That passes, unlike real sharing.
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

fn collect(range: Range<usize>, page: usize, found: &mut Vec<Range<usize>>) -> io::Result<()> {
    const AT_ONCE: usize = 1024;
    for start in range.clone().step_by(AT_ONCE * page) {
        let count = (range.end - start).div_ceil(page).min(AT_ONCE);
        let mut state = [0u8; AT_ONCE];
        // SAFETY: `state` has one byte of room for each page asked about.
        let result =
            unsafe { mincore(start as *const c_void, count * page, state.as_mut_ptr().cast()) };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        for (i, bits) in state[..count].iter().enumerate() {
            let own = bits & (MINCORE_ANONYMOUS | MINCORE_COPIED) != 0;
            if own && bits & MINCORE_MODIFIED != 0 {
                found.push(start + i * page..start + (i + 1) * page);
            }
        }
    }
    Ok(())
}
