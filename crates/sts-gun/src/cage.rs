//! Takes away what a ruined process could do to others.

use std::io;

/// Whether [`cage`] does anything here.
pub const CAGED: bool = cfg!(target_os = "linux");

/// Gives up, for good, everything except using memory, the files that are already
/// open, and taking calls on sockets that already listen. Opening files, calling
/// out, starting programs and signalling other processes are gone: an attempt
/// ends the process. Applies to all threads.
///
/// Only on Linux. The sandbox of macOS takes 9 ms to enter and adds 3 MB of memory
/// that nobody uses, which would make engines look tougher than they are.
pub fn cage() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    linux::allow_few()?;
    Ok(())
}

/// A looser cage, for a process that must still start others: it gives up, for
/// good, signalling and inspecting processes, removing and renaming files, and
/// the network, except for connections that are open or come in. Processes it
/// starts are held by the same rules.
pub fn disarm() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    linux::allow_most()?;
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{c_int, c_long, c_ulong};
    use std::io;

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
    /// Where the filter finds the call number, the architecture and the first
    /// argument.
    const NUMBER: u32 = 0;
    const ARCHITECTURE: u32 = 4;
    const FIRST_ARGUMENT: u32 = 16;
    /// Sockets that only reach this computer.
    const LOCAL: u32 = 1;

    fn step(code: u16, value: u32) -> Instruction {
        Instruction { code, if_true: 0, if_false: 0, value }
    }

    /// Runs the next instruction only if the loaded value is `value`.
    fn if_equal(value: u32) -> Instruction {
        Instruction { code: JUMP_IF_EQUAL, if_true: 0, if_false: 1, value }
    }

    /// Runs the next instruction unless the loaded value is `value`.
    fn unless_equal(value: u32) -> Instruction {
        Instruction { code: JUMP_IF_EQUAL, if_true: 1, if_false: 0, value }
    }

    fn start() -> Vec<Instruction> {
        vec![
            step(LOAD, ARCHITECTURE),
            unless_equal(calls::ARCHITECTURE),
            step(RETURN, KILL_PROCESS),
            step(LOAD, NUMBER),
        ]
    }

    pub fn allow_few() -> io::Result<()> {
        let mut filter = start();
        for &call in calls::ALLOWED {
            filter.extend([if_equal(call), step(RETURN, ALLOW)]);
        }
        filter.push(step(RETURN, KILL_PROCESS));
        lock(&filter)
    }

    pub fn allow_most() -> io::Result<()> {
        let mut filter = start();
        for &call in calls::HARMFUL {
            filter.extend([if_equal(call), step(RETURN, KILL_PROCESS)]);
        }
        filter.extend([
            // Anything else that is not a new socket is fine.
            unless_equal(calls::SOCKET),
            step(RETURN, ALLOW),
            step(LOAD, FIRST_ARGUMENT),
            unless_equal(LOCAL),
            step(RETURN, KILL_PROCESS),
            step(RETURN, ALLOW),
        ]);
        lock(&filter)
    }

    /// Applies to all threads, and to every process started from here on.
    fn lock(filter: &[Instruction]) -> io::Result<()> {
        const PR_SET_NO_NEW_PRIVS: c_int = 38;
        const SET_MODE_FILTER: c_int = 1;
        const ALL_THREADS: c_int = 1;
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

    #[cfg(target_arch = "x86_64")]
    mod calls {
        pub const ARCHITECTURE: u32 = 0xC000_003E;
        pub const SECCOMP: std::ffi::c_long = 317;
        /// Memory, waiting for other threads, open files, and leaving. The standard
        /// library asks for the number of a thread the first time it has to wait.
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
            288, // accept4
        ];
        pub const SOCKET: u32 = 41;
        pub const HARMFUL: &[u32] = &[
            48,  // shutdown, which would close the port for all supervisors
            62,  // kill
            76,  // truncate
            82,  // rename
            84,  // rmdir
            87,  // unlink
            101, // ptrace
            129, // rt_sigqueueinfo
            165, // mount
            166, // umount2
            169, // reboot
            200, // tkill
            234, // tgkill
            263, // unlinkat
            264, // renameat
            297, // rt_tgsigqueueinfo
            311, // process_vm_writev
            316, // renameat2
            424, // pidfd_send_signal
        ];
    }

    #[cfg(target_arch = "aarch64")]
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
            242, // accept4
        ];
        pub const SOCKET: u32 = 198;
        pub const HARMFUL: &[u32] = &[
            35,  // unlinkat
            38,  // renameat
            39,  // umount2
            40,  // mount
            45,  // truncate
            117, // ptrace
            129, // kill
            130, // tkill
            131, // tgkill
            138, // rt_sigqueueinfo
            142, // reboot
            210, // shutdown, which would close the port for all supervisors
            240, // rt_tgsigqueueinfo
            271, // process_vm_writev
            276, // renameat2
            424, // pidfd_send_signal
        ];
    }
}
