use std::ffi::c_int;

unsafe extern "C" {
    fn signal(number: c_int, handler: extern "C" fn(c_int)) -> usize;
    fn _exit(code: c_int) -> !;
}

/// Bus error and bad system call have different numbers on each system.
const DIFFERENT: [c_int; 2] = if cfg!(target_os = "macos") { [10, 12] } else { [7, 31] };

/// Makes a crash end the process at once. Otherwise the system may write a crash
/// report for every engine that dies, thousands in one experiment.
pub fn die_quietly() {
    extern "C" fn leave(_: c_int) {
        // SAFETY: allowed in a signal handler, and it does not return.
        unsafe { _exit(70) }
    }
    // Illegal instruction, trap, abort, arithmetic, bad address.
    for number in [4, 5, 6, 8, 11].into_iter().chain(DIFFERENT) {
        // SAFETY: the handler only calls `_exit`.
        unsafe { signal(number, leave) };
    }
}
