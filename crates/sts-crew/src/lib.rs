//! One server run by several separate processes, any of which may be destroyed.
//!
//! Every request goes to three **engines**. A **supervisor** passes on an answer
//! only when most of them agree on both the reply and the state they ended up in.
//! An engine that disagrees, dies or goes silent is replaced by a new one that
//! continues from the state its peers agree on.
//!
//! There are two ways to use this:
//!
//! - [`Crew`]: the supervisor is part of the calling program, which must be
//!   trusted. Only the engines can be hit.
//! - [`Server`]: the supervisor is a process of its own and can be hit too. It
//!   keeps nothing that cannot be found again. Only the caller must be trusted:
//!   it starts another supervisor when one dies, accepts an answer only if two
//!   engines vouch for it, and ends the engines that are no longer needed.
//!
//! [`Shooter`] does the damage, through a line of its own into each process.

mod engine;
mod nest;
mod outside;
mod proof;
mod protocol;
mod serve;
mod shooter;
mod state;
mod supervisor;

pub use outside::{Gone, Report, Server};
pub use shooter::{Shooter, Target};
pub use sts_gun::Part;
pub use supervisor::{Cause, Crew, Launcher, Lost, Replaced};

/// Call this first in `main`. If this program was started as an engine or a
/// supervisor, it works until it is told to stop and never returns.
pub fn run_if_asked() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        [engine::ENGINE, memory, place, pid_file] => engine::run(memory, place, pid_file.as_ref()),
        [serve::SUPERVISOR, memory, folder, task, number] => {
            serve::run(memory, folder.as_ref(), task, number)
        }
        _ => return,
    };
    std::process::exit(i32::from(result.is_err()));
}
