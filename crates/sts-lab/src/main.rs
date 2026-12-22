//! Fires at the server under controlled conditions and counts what happens.
//! The same seed always gives the same shots, whatever the number of threads.

mod bench;
mod campaign;
mod siege;
mod stats;
mod topple;
mod traffic;
mod wreck;

use std::process::ExitCode;

const HELP: &str = "\
sts-lab <experiment> [--seed N] [--trials N]

  campaign   one flip per run at a random moment, sorted by what it did
  siege      steady fire with regular repairs, until something breaks
  wreck      real engine processes destroyed in the middle of their work
  topple     the same for the supervisor, and then for all processes
  bench      what the protection costs in speed
";

/// Reads `--name value` from the command line.
fn option(args: &[String], name: &str, default: u64) -> Result<u64, String> {
    let Some(at) = args.iter().position(|a| a == name) else { return Ok(default) };
    let value = args.get(at + 1).ok_or(format!("{name} needs a number"))?;
    value.parse().map_err(|_| format!("{name} needs a number, not `{value}`"))
}

fn run(args: &[String]) -> Result<(), String> {
    let seed = option(args, "--seed", 1)?;
    let mut failures = 0;
    match args.first().map(String::as_str) {
        Some("campaign") => campaign::report(seed, option(args, "--trials", 10_000)?),
        Some("siege") => siege::report(seed, option(args, "--trials", 200)?),
        Some("wreck") => failures = wreck::report(seed, option(args, "--trials", 10_000)?),
        Some("topple") => failures = topple::report(seed, option(args, "--trials", 10_000)?),
        Some("bench") => bench::report(),
        _ => return Err(HELP.into()),
    }
    if failures > 0 {
        return Err(format!("{failures} wrong replies or lost servers, and there should be none"));
    }
    Ok(())
}

fn main() -> ExitCode {
    // Some experiments start this same program again, as an engine or a
    // supervisor.
    sts_crew::run_if_asked();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
