//! A tiny web server whose entire state lives in one block of memory, the
//! *arena*, so that any bit of it can be flipped while it runs.
//!
//! The arena comes in four kinds behind one [`Memory`] trait: [`Plain`] stores
//! one copy, [`Secded`] adds check bits, [`Voted`] stores three copies and takes
//! a majority vote, and [`Mirrored`] stores two copies that each have check bits.
//! The program inside cannot tell them apart.

pub mod asm;
pub mod host;
pub mod isa;
pub mod memory;
pub mod rng;
pub mod site;
pub mod vm;

pub use host::{Outcome, serve};
pub use memory::{Memory, Mirrored, Plain, Secded, Trap, Voted};
pub use rng::Rng;
