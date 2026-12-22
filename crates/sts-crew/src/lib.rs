//! One server run by several separate engine processes, normally three.
//!
//! Every request goes to all of them. The supervisor passes on an answer only
//! when most engines agree on both the reply and the state they ended up in. An
//! engine that disagrees, dies or goes silent is killed, and a new one continues
//! from the state its peers agree on.
//!
//! So any one of three engines may be destroyed at any moment: its arena, its
//! interpreter's working memory, its stack, its heap and, on Linux, its machine
//! code. The supervisor itself is
//! trusted. It lives in `supervisor.rs` and `protocol.rs` and nowhere else.
//!
//! A crew of one has nobody to disagree with. It is what the unprotected server
//! runs on, so that both servers can be hurt in the same way.

mod engine;
mod harm;
mod protocol;
mod supervisor;

pub use engine::run_if_asked;
pub use sts_gun::Part;
pub use supervisor::{Cause, Crew, Launcher, Lost, Replaced};
