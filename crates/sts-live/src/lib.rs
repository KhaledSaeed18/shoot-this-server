//! The public range. The same small web server runs twice: once on one engine
//! with plain memory, and once on three engines that repair and rebuild
//! themselves. Visitors pull the trigger; this process picks where shots land.
//!
//! Everything in this crate is trusted and is never shot at.

pub mod contestant;
mod json;
mod limit;
pub mod range;
pub mod web;
