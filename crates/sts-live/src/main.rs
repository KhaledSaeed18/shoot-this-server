//! Opens the range. See the library for what it does.

use std::net::TcpListener;
use std::process::ExitCode;
use std::sync::Arc;
use sts_live::{range, web};

const HELP: &str = "\
sts-live [--listen ADDRESS] [--behind-proxy]

  --listen        where to listen, 127.0.0.1:7070 unless given
  --behind-proxy  take visitor addresses from X-Forwarded-For; use this only
                  when a proxy you control sets that header
";

fn main() -> ExitCode {
    // Every engine is this same program, started again.
    sts_crew::run_if_asked();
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
    let range = match std::env::current_exe().and_then(|program| range::Range::new(&program)) {
        Ok(range) => Arc::new(range),
        Err(e) => {
            eprintln!("cannot start the engines: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("The range is open on http://{listen}");
    let engine = Arc::clone(&range);
    std::thread::spawn(move || engine.run());
    web::accept(&listener, &range, behind_proxy);
    ExitCode::SUCCESS
}
