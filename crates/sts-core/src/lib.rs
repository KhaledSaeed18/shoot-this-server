//! A tiny web server whose entire state lives in one block of memory, the
//! *arena*, so that any bit of it can be flipped while it runs.
//!
//! The arena comes in three kinds behind one [`Memory`] trait: [`Plain`] stores
//! one copy, [`Voted`] stores three and takes a majority vote, and [`Secded`]
//! stores one copy plus check bits. The program inside cannot tell them apart.

pub mod asm;
pub mod host;
pub mod isa;
pub mod memory;
pub mod rng;
pub mod site;
pub mod vm;

pub use host::{Outcome, serve};
pub use memory::{Memory, Plain, Secded, Trap, Voted};
pub use rng::Rng;
