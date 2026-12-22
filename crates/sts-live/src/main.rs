//! The public range. Two copies of the same small web server run side by side,
//! one on plain memory and one that repairs itself. Visitors pull the trigger;
//! this process picks where the shots land.
//!
//! Everything in this crate is trusted and is never shot at.

mod contestant;
mod json;
mod limit;
mod range;
mod web;

use std::net::TcpListener;
use std::process::ExitCode;
use std::sync::Arc;

const HELP: &str = "\
sts-live [--listen ADDRESS] [--behind-proxy]

  --listen        where to listen, 127.0.0.1:7070 unless given
  --behind-proxy  take visitor addresses from X-Forwarded-For; use this only
                  when a proxy you control sets that header
";

fn main() -> ExitCode {
    let mut listen = "127.0.0.1:7070".to_string();
    let mut behind_proxy = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.len()) {
            ("--behind-proxy", _) => behind_proxy = true,
            ("--listen", 1..) => listen = args.next().unwrap_or_default(),
            _ => {
                eprint!("{HELP}");
                return ExitCode::FAILURE;
            }
        }
    }
    let listener = match TcpListener::bind(&listen) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("cannot listen on {listen}: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("The range is open on http://{listen}");
    let range = Arc::new(range::Range::new());
    let engine = Arc::clone(&range);
    std::thread::spawn(move || engine.run());
    web::accept(&listener, &range, behind_proxy);
    ExitCode::SUCCESS
}
