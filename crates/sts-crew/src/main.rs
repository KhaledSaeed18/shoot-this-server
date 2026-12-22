//! An engine on its own, for the tests. Real programs start themselves again
//! through [`sts_crew::run_if_asked`].

fn main() {
    if !sts_crew::run_if_asked() {
        eprintln!("This program is started by a supervisor, not by hand.");
        std::process::exit(2);
    }
}
