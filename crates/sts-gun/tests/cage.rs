//! On Linux, a caged process can work and shoot itself, and nothing else.

use std::io::Write;
use std::process::{Command, Output};
use sts_core::Rng;
use sts_gun::{Gun, Part};

const ATTEMPTS: [&str; 5] = ["work", "read", "write", "connect", "start"];

fn main() {
    if let Some(attempt) = std::env::args().nth(1).filter(|a| ATTEMPTS.contains(&a.as_str())) {
        return caged(&attempt);
    }
    for attempt in ATTEMPTS.into_iter().filter(|&a| sts_gun::CAGED || a == "work") {
        let program = std::env::current_exe().unwrap();
        let output: Output = Command::new(program).arg(attempt).output().unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.starts_with("caged"), "{attempt}: {output:?}");
        assert!(!text.contains("escaped"), "{attempt}: {output:?}");
        if attempt == "work" {
            assert!(output.status.success() && text.ends_with("stayed\n"), "{output:?}");
        }
        println!("test {attempt} ... ok");
    }
}

/// Goes into the cage, shows that normal work and the gun still function there,
/// and then attempts to get out.
fn caged(attempt: &str) {
    let mut gun = Gun::new().expect("a gun");
    let (ready, wait) = std::sync::mpsc::channel();
    let (go, start) = std::sync::mpsc::channel::<()>();
    let other = std::thread::spawn(move || {
        ready.send(()).expect("still there");
        start.recv().expect("still there");
        vec![1u8; 1 << 20].iter().map(|&b| u32::from(b)).sum::<u32>()
    });
    wait.recv().expect("a thread");
    sts_gun::cage().expect("a cage");
    go.send(()).expect("still there");
    assert_eq!(other.join().expect("no panic"), 1 << 20);
    gun.aim().expect("targets");
    assert!(gun.targets(Part::Data).count() > 0);
    // SAFETY: zero shots change nothing.
    unsafe { gun.fire(Part::All, 0, &mut Rng::new(1)) };
    println!("caged");
    std::io::stdout().flush().expect("stdout stays open");
    let escaped = match attempt {
        "read" => std::fs::read("/etc/hosts").is_ok(),
        "write" => std::fs::write(std::env::temp_dir().join("sts-escaped"), "x").is_ok(),
        "connect" => std::net::UdpSocket::bind("127.0.0.1:0").is_ok(),
        "start" => Command::new("/bin/echo").status().is_ok(),
        _ => false,
    };
    println!("{}", if escaped { "escaped" } else { "stayed" });
}
