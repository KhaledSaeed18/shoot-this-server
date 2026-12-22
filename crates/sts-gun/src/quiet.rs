use std::ffi::{c_int, c_short};
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
type Count = std::ffi::c_uint;
#[cfg(not(target_os = "macos"))]
type Count = std::ffi::c_ulong;

#[repr(C)]
struct Watched {
    fd: c_int,
    wanted: c_short,
    happened: c_short,
}

unsafe extern "C" {
    fn signal(number: c_int, handler: usize) -> usize;
    fn _exit(code: c_int) -> !;
    fn kill(process: c_int, number: c_int) -> c_int;
    fn setpgid(process: c_int, group: c_int) -> c_int;
    fn listen(socket: c_int, waiting: c_int) -> c_int;
    fn poll(watched: *mut Watched, count: Count, milliseconds: c_int) -> c_int;
}

/// Bus error and bad system call have different numbers on each system.
const DIFFERENT: [c_int; 2] = if cfg!(target_os = "macos") { [10, 12] } else { [7, 31] };
const CHILD_ENDED: c_int = if cfg!(target_os = "macos") { 20 } else { 17 };
const KILL: c_int = 9;
const READABLE: c_short = 1;
const IGNORE: usize = 1;

/// Makes a crash end the process at once. Otherwise the system may write a crash
/// report for every process that dies, thousands in one experiment.
pub fn die_quietly() {
    extern "C" fn leave(_: c_int) {
        // SAFETY: allowed in a signal handler, and it does not return.
        unsafe { _exit(70) }
    }
    // Illegal instruction, trap, abort, arithmetic, bad address.
    for number in [4, 5, 6, 8, 11].into_iter().chain(DIFFERENT) {
        // SAFETY: the handler only calls `_exit`.
        unsafe { signal(number, leave as extern "C" fn(c_int) as usize) };
    }
}

/// Lets the system clear away child processes that end, because this process
/// will not ask what became of them.
pub fn forget_children() {
    // SAFETY: ignoring a signal runs no code.
    unsafe { signal(CHILD_ENDED, IGNORE) };
}

/// Whether somebody calls within `limit`. A time limit on the socket itself would be
/// simpler, but macOS ignores it when waiting for a caller.
pub fn wait_for_caller(port: &impl AsFd, limit: Duration) -> io::Result<bool> {
    let mut port = Watched { fd: port.as_fd().as_raw_fd(), wanted: READABLE, happened: 0 };
    let limit = c_int::try_from(limit.as_millis()).unwrap_or(c_int::MAX);
    // SAFETY: points to one entry that outlives the call.
    match unsafe { poll(&raw mut port, 1, limit) } {
        0 => Ok(false),
        1.. => Ok(true),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Makes a socket take calls, even if somebody who shares it has stopped that. Nothing
/// happens to one that still does, or to those who are waiting there.
pub fn listen_again(socket: &impl AsFd) -> io::Result<()> {
    // The system lowers this to the most it allows.
    const WAITING: c_int = 4096;
    // SAFETY: plain numbers; no memory is involved.
    match unsafe { listen(socket.as_fd().as_raw_fd(), WAITING) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Ends another process at once. Only for a caller that is never shot at: with
/// one flipped bit in `process` this would hit somebody else.
pub fn end_process(process: u32) {
    // Zero and negative numbers mean whole groups of processes, and 1 is the
    // system's own.
    if let Ok(process @ 2..) = c_int::try_from(process) {
        // SAFETY: sends a signal; no memory is involved.
        unsafe { kill(process, KILL) };
    }
}

/// Like [`end_process`], for a process that leads a group, and everyone in it.
pub fn end_group(leader: u32) {
    if let Ok(leader @ 2..) = c_int::try_from(leader) {
        // SAFETY: sends a signal; no memory is involved.
        unsafe { kill(-leader, KILL) };
    }
}

/// Waits until everyone in a group that was ended is gone. Until then they may still
/// take calls, and look alive. Does not wait longer than `limit`.
pub fn wait_for_group(leader: u32, limit: Duration) {
    let Ok(leader @ 2..) = c_int::try_from(leader) else { return };
    let until = Instant::now() + limit;
    // SAFETY: number 0 sends nothing, and only asks whether somebody is there.
    while unsafe { kill(-leader, 0) } == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Makes this process the leader of a group of its own, so that it no longer ends
/// together with whoever started it.
pub fn leave_group() -> io::Result<()> {
    // SAFETY: zeros mean this process; no memory is involved.
    match unsafe { setpgid(0, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
