//! Takes away what a ruined process could do to others.

use std::io;

/// Whether [`cage`] does anything here.
pub const CAGED: bool = cfg!(target_os = "linux");

/// Gives up, for good, everything except using memory and the files that are
/// already open. Opening files, using the network, starting programs and
/// signalling other processes are gone: an attempt ends the process. Applies to
/// all threads.
///
/// Only on Linux. The sandbox of macOS takes 9 ms to enter and adds 3 MB of memory
/// that nobody uses, which would make engines look tougher than they are.
pub fn cage() -> io::Result<()> {
    if CAGED { lock() } else { Ok(()) }
}

#[cfg(not(target_os = "linux"))]
fn lock() -> io::Result<()> {
    unreachable!("there is no cage on this system")
}

#[cfg(target_os = "linux")]
fn lock() -> io::Result<()> {
    use std::ffi::{c_int, c_long, c_ulong};

    #[repr(C)]
    struct Instruction {
        code: u16,
        if_true: u8,
        if_false: u8,
        value: u32,
    }
    #[repr(C)]
    struct Program {
        length: u16,
        start: *const Instruction,
    }
    unsafe extern "C" {
        fn prctl(option: c_int, a: c_ulong, b: c_ulong, c: c_ulong, d: c_ulong) -> c_int;
        fn syscall(number: c_long, ...) -> c_long;
    }

    const LOAD: u16 = 0x20;
    const JUMP_IF_EQUAL: u16 = 0x15;
    const RETURN: u16 = 0x06;
    const ALLOW: u32 = 0x7FFF_0000;
    const KILL_PROCESS: u32 = 0x8000_0000;
    const PR_SET_NO_NEW_PRIVS: c_int = 38;
    const SET_MODE_FILTER: c_int = 1;
    const ALL_THREADS: c_int = 1;

    // The filter sees the call number at offset 0 and the architecture at 4.
    let step = |code, value| Instruction { code, if_true: 0, if_false: 0, value };
    let mut filter = vec![
        step(LOAD, 4),
        Instruction { code: JUMP_IF_EQUAL, if_true: 1, if_false: 0, value: calls::ARCHITECTURE },
        step(RETURN, KILL_PROCESS),
        step(LOAD, 0),
    ];
    for &call in calls::ALLOWED {
        filter.push(Instruction { code: JUMP_IF_EQUAL, if_true: 0, if_false: 1, value: call });
        filter.push(step(RETURN, ALLOW));
    }
    filter.push(step(RETURN, KILL_PROCESS));
    let program = Program { length: filter.len() as u16, start: filter.as_ptr() };
    // SAFETY: plain numbers, and a filter that stays alive during the call.
    let result = unsafe {
        if prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(io::Error::last_os_error());
        }
        syscall(calls::SECCOMP, SET_MODE_FILTER, ALL_THREADS, &raw const program)
    };
    match result {
        0 => Ok(()),
        // A positive number names a thread that could not be included.
        1.. => Err(io::Error::other("a thread could not be caged")),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Memory, waiting for other threads, open files, and leaving. The standard
/// library asks for the number of a thread the first time it has to wait.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod calls {
    pub const ARCHITECTURE: u32 = 0xC000_003E;
    pub const SECCOMP: std::ffi::c_long = 317;
    pub const ALLOWED: &[u32] = &[
        0,   // read
        1,   // write
        3,   // close
        9,   // mmap
        10,  // mprotect
        11,  // munmap
        12,  // brk
        14,  // rt_sigprocmask
        15,  // rt_sigreturn
        17,  // pread64
        18,  // pwrite64
        20,  // writev
        24,  // sched_yield
        25,  // mremap
        28,  // madvise
        60,  // exit
        131, // sigaltstack
        186, // gettid
        202, // futex
        219, // restart_syscall
        228, // clock_gettime
        231, // exit_group
    ];
}

#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
mod calls {
    pub const ARCHITECTURE: u32 = 0xC000_00B7;
    pub const SECCOMP: std::ffi::c_long = 277;
    pub const ALLOWED: &[u32] = &[
        57,  // close
        63,  // read
        64,  // write
        66,  // writev
        67,  // pread64
        68,  // pwrite64
        93,  // exit
        94,  // exit_group
        98,  // futex
        113, // clock_gettime
        124, // sched_yield
        128, // restart_syscall
        132, // sigaltstack
        135, // rt_sigprocmask
        139, // rt_sigreturn
        178, // gettid
        214, // brk
        215, // munmap
        216, // mremap
        222, // mmap
        226, // mprotect
        233, // madvise
    ];
}
