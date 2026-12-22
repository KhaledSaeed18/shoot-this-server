//! Hurts every process of a server on a real port, the supervisor included.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use sts_core::host::get;
use sts_core::site::SITE;
use sts_core::{Memory, Mirrored, Outcome, Plain, Rng, serve};
use sts_crew::{Cause, Part, Report, Server, Target};

fn server() -> Server {
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    Server::start(env!("CARGO_BIN_EXE_sts-engine").as_ref(), Mirrored::NAME, port).unwrap()
}

/// The real program, but every supervisor does `first` before it begins.
fn script(name: &str, first: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = std::env::temp_dir().join(format!("sts-{name}-{}", std::process::id()));
    let engine = env!("CARGO_BIN_EXE_sts-engine");
    std::fs::write(&program, format!("#!/bin/sh\n{first}\nexec '{engine}' \"$@\"\n")).unwrap();
    std::fs::set_permissions(&program, PermissionsExt::from_mode(0o700)).unwrap();
    program
}

/// A server that is never hurt, to compare with.
struct Golden(Plain);

impl Golden {
    fn new() -> Self {
        Golden(Plain::from_image(&SITE.image))
    }

    fn reply(&mut self, path: &str) -> Vec<u8> {
        let Outcome::Reply(reply) = serve(&mut self.0, &get(path)) else { panic!() };
        reply
    }

    fn check(&mut self, server: &mut Server, path: &str) {
        let reply = server.ask(&get(path)).expect("somebody answers");
        let right = self.reply(path);
        assert!(
            reply == right,
            "{path}: {:?} instead of {:?}, {:?}",
            String::from_utf8_lossy(&reply),
            String::from_utf8_lossy(&right),
            server.reports()
        );
    }
}

/// The news travels on its own way, so it may be a little later than the answers.
fn restarts(server: &mut Server) -> usize {
    std::thread::sleep(Duration::from_millis(200));
    server.reports().iter().filter(|r| matches!(r, Report::Restarted(_))).count()
}

fn is_running(process: &str) -> bool {
    std::process::Command::new("ps").args(["-p", process]).output().unwrap().status.success()
}

#[test]
fn supervisors_come_and_go_and_nobody_notices() {
    let (mut server, mut golden) = (server(), Golden::new());
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        for path in ["/", "/visits", "/prime?n=7919", "/nope"] {
            golden.check(&mut server, path);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let reports = server.reports();
    let renewed = reports.iter().filter(|r| matches!(r, Report::Replaced(_))).count();
    assert!(renewed >= 2, "{reports:?}");
    assert!(!reports.iter().any(|r| matches!(r, Report::Restarted(_))), "{reports:?}");
}

#[test]
fn a_supervisor_that_hangs_is_replaced() {
    let (mut server, mut golden) = (server(), Golden::new());
    golden.check(&mut server, "/visits");
    server.reports();
    server.shooter().freeze(Target::Supervisor);
    golden.check(&mut server, "/visits");
    golden.check(&mut server, "/visits");
    assert_eq!(restarts(&mut server), 1);
}

/// Whatever keeps supervisors from answering, it is no reason to give up engines that
/// are fine, and the memory with them.
#[test]
fn healthy_engines_outlast_a_long_row_of_bad_supervisors() {
    let hang = std::env::temp_dir().join(format!("sts-hang-{}", std::process::id()));
    let program = script("slow", &format!("while [ -e {hang:?} ]; do /bin/sleep 0.05; done"));
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut server = Server::start(&program, Mirrored::NAME, port).unwrap();
    let mut golden = Golden::new();
    golden.check(&mut server, "/visits");
    std::fs::write(&hang, "").unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_secs(7));
            std::fs::remove_file(&hang).unwrap();
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            golden.check(&mut server, "/visits");
        }
    });
    let reports = server.reports();
    assert!(!reports.iter().any(|r| matches!(r, Report::New)), "{reports:?}");
    assert!(reports.iter().any(|r| matches!(r, Report::Restarted(_))), "{reports:?}");
    std::fs::remove_file(&program).unwrap();
}

/// A supervisor that was hit may do what it was not told, and begin a new server while
/// the old one is fine. Nobody may ever see an answer from that one.
#[test]
fn a_mad_supervisor_cannot_begin_a_new_server() {
    let mad = std::env::temp_dir().join(format!("sts-mad-{}", std::process::id()));
    let begin = "if [ -e MAD ] && [ $1 = --sts-supervisor ]; then set -- $1 $2 $3 begin $5; fi";
    let program = script("confused", &begin.replace("MAD", mad.to_str().unwrap()));
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut server = Server::start(&program, Mirrored::NAME, port).unwrap();
    let mut golden = Golden::new();
    for _ in 0..3 {
        golden.check(&mut server, "/visits");
        std::fs::write(&mad, "").unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(1500));
                std::fs::remove_file(&mad).unwrap();
            });
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(1600) {
                golden.check(&mut server, "/visits");
            }
        });
    }
    let reports = server.reports();
    assert!(!reports.iter().any(|r| matches!(r, Report::New)), "{reports:?}");
    std::fs::remove_file(&program).unwrap();
}

/// All supervisors share one port, so a damaged one can close it for its successors too.
#[test]
fn a_port_that_was_closed_for_everybody_opens_again() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let shared = TcpStream::from(OwnedFd::from(port.try_clone().unwrap()));
    let program = env!("CARGO_BIN_EXE_sts-engine");
    let mut server = Server::start(program.as_ref(), Mirrored::NAME, port).unwrap();
    let mut golden = Golden::new();
    for _ in 0..3 {
        golden.check(&mut server, "/visits");
        // On a port that takes calls this means: no more calls, for nobody.
        let _ = shared.shutdown(std::net::Shutdown::Both);
        golden.check(&mut server, "/visits");
    }
    let reports = server.reports();
    assert!(!reports.iter().any(|r| matches!(r, Report::New)), "{reports:?}");
}

/// A supervisor with a damaged folder name or clock can start engines that nobody else
/// finds, and work with them. What only they know is gone when it ends, so nobody may
/// ever see an answer that only they remember.
#[test]
fn engines_that_cannot_be_found_do_not_count() {
    let hidden = std::env::temp_dir().join(format!("sts-hidden-{}", std::process::id()));
    // These find the engines, but new ones go where the outside does not look.
    let hide = "if [ -e HIDDEN ] && [ $1 = --sts-supervisor ]; then
        if [ ! -d $3/h ]; then
            mkdir $3/h && ln -s $3/*.line $3/*.gun $3/*.pid $3/*.note $3/agreed $3/h
        fi
        set -- $1 $2 $3/h $4 $5
    fi";
    let program = script("hiding", &hide.replace("HIDDEN", hidden.to_str().unwrap()));
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut server = Server::start(&program, Mirrored::NAME, port).unwrap();
    let mut golden = Golden::new();
    golden.check(&mut server, "/visits");
    std::fs::write(&hidden, "").unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            // Long enough to replace every engine.
            std::thread::sleep(Duration::from_secs(5));
            std::fs::remove_file(&hidden).unwrap();
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(6) {
            golden.check(&mut server, "/visits");
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let reports = server.reports();
    assert!(!reports.iter().any(|r| matches!(r, Report::New)), "{reports:?}");
    std::fs::remove_file(&program).unwrap();
}

#[test]
fn supervisors_come_and_go_even_if_nobody_asks() {
    let mut server = server();
    std::thread::sleep(Duration::from_millis(3500));
    let reports = server.reports();
    assert!(reports.len() >= 2, "{reports:?}");
    assert!(reports.iter().all(|r| matches!(r, Report::Replaced(_))), "{reports:?}");
    server.shooter().freeze(Target::Supervisor);
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(restarts(&mut server), 1);
}

#[test]
fn a_supervisor_that_is_ruined_is_replaced() {
    let (mut server, mut golden) = (server(), Golden::new());
    let mut shooter = server.shooter();
    for round in 0..40 {
        golden.check(&mut server, "/visits");
        shooter.aim(Target::Supervisor);
        shooter.fire(Target::Supervisor, Part::Data, round, 20_000);
    }
    golden.check(&mut server, "/visits");
    let restarts = restarts(&mut server);
    assert!(restarts > 20, "20,000 flips should usually be fatal: {restarts}");
}

#[test]
fn the_supervisor_and_two_engines_can_be_lost_together() {
    let (mut server, mut golden) = (server(), Golden::new());
    let mut shooter = server.shooter();
    for survivor in 0..3 {
        golden.check(&mut server, "/visits");
        for i in (0..3).filter(|&i| i != survivor) {
            shooter.kill(i);
        }
        shooter.freeze(Target::Supervisor);
        golden.check(&mut server, "/visits");
    }
}

/// The limit of the design. It says so, and carries on with an empty memory.
#[test]
fn a_new_server_is_ready_to_be_shot() {
    for seed in 0..8 {
        let mut server = server();
        server.shooter().fire(Target::Supervisor, Part::All, seed, 10_000);
        Golden::new().check(&mut server, "/visits");
        let reports = server.reports();
        assert!(!reports.iter().any(|r| matches!(r, Report::New)), "{reports:?}");
    }
}

/// All supervisors share the socket of the port, so its settings outlive them.
#[test]
fn a_supervisor_cannot_spoil_the_port_for_the_next() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let same = TcpStream::from(OwnedFd::from(port.try_clone().unwrap()));
    let program = env!("CARGO_BIN_EXE_sts-engine").as_ref();
    let mut server = Server::start(program, Mirrored::NAME, port).unwrap();
    let mut golden = Golden::new();
    for spoil in [
        |port: &TcpStream| port.set_read_timeout(Some(Duration::from_millis(1))).unwrap(),
        |port: &TcpStream| port.set_nonblocking(true).unwrap(),
    ] {
        spoil(&same);
        for _ in 0..6 {
            golden.check(&mut server, "/visits");
            std::thread::sleep(Duration::from_millis(300));
        }
        let reports = server.reports();
        assert!(!reports.iter().any(|r| matches!(r, Report::New)), "{reports:?}");
        let restarts = reports.iter().filter(|r| matches!(r, Report::Restarted(_))).count();
        assert!(restarts <= 1, "{reports:?}");
    }
}

/// One flipped bit can turn an order into another, and a supervisor gives the same
/// order to all engines. So there must be none that harms them.
#[test]
fn no_order_of_a_mad_supervisor_harms_the_engines() {
    let (mut server, mut golden) = (server(), Golden::new());
    golden.check(&mut server, "/visits");
    for file in std::fs::read_dir(server.folder()).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_none_or(|kind| kind != "line") {
            continue;
        }
        let mut line = UnixStream::connect(file).unwrap();
        std::thread::spawn(move || {
            // Few enough to fit in the line before anybody reads them.
            for kind in 0..32 {
                for body in [&[][..], &[0xFF; 40]] {
                    let length = (body.len() as u32).to_le_bytes();
                    let order = [&[kind, 0, 0, 0, 0], &length[..], body].concat();
                    line.write_all(&order).unwrap();
                }
            }
            // Stay until all of it was heard.
            line.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            while line.read(&mut [0; 4096]).is_ok_and(|n| n > 0) {
                line.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            }
        });
    }
    // They hear it once the supervisor of now has left.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        golden.check(&mut server, "/visits");
        std::thread::sleep(Duration::from_millis(5));
    }
    let reports = server.reports();
    let fine = |r: &Report| matches!(r, Report::Replaced(r) if r.cause == Cause::Renewed);
    assert!(reports.iter().all(fine), "{reports:?}");
}

#[test]
fn losing_all_engines_starts_a_new_server() {
    let mut server = server();
    let first = Golden::new().reply("/visits");
    assert_eq!(server.ask(&get("/visits")).unwrap(), first);
    assert_ne!(server.ask(&get("/visits")).unwrap(), first);
    server.reports();
    let mut shooter = server.shooter();
    for i in 0..3 {
        shooter.kill(i);
    }
    assert_eq!(server.ask(&get("/visits")).unwrap(), first);
    let until = Instant::now() + Duration::from_secs(2);
    while !server.reports().iter().any(|r| matches!(r, Report::New)) {
        assert!(Instant::now() < until, "nobody said that this is a new server");
    }
}

#[test]
fn asking_again_with_the_same_key_counts_once() {
    let mut server = server();
    let address = server.address();
    let call = |sent: &[u8]| {
        let mut line = TcpStream::connect(address).unwrap();
        line.write_all(sent).unwrap();
        let mut reply = Vec::new();
        line.read_to_end(&mut reply).unwrap();
        reply
    };
    let first = server.prepare(&get("/visits"));
    let reply = call(first.bytes());
    assert_eq!(call(first.bytes()), reply);
    let reply = String::from_utf8(server.accept(&reply).unwrap()).unwrap();
    assert!(reply.contains("Visit number 1."), "{reply}");
    // Without a seal, or with a wrong one, nothing happens.
    for _ in 0..10 {
        for headers in ["", "Idempotency-Key: 6\r\n", "Idempotency-Key: 6\r\nSeal: 6\r\n"] {
            assert_eq!(call(format!("GET /visits HTTP/1.1\r\n{headers}\r\n").as_bytes()), b"");
        }
    }
    let second = server.ask(&get("/visits")).unwrap();
    let second = String::from_utf8(second).unwrap();
    assert!(second.contains("Visit number 2."), "{second}");
    assert_eq!(restarts(&mut server), 0, "rude clients are no reason to stop");
}

#[test]
fn slow_and_silly_clients_only_hold_it_up_for_a_moment() {
    let (mut server, mut golden) = (server(), Golden::new());
    golden.check(&mut server, "/visits");
    let silent = TcpStream::connect(server.address()).unwrap();
    let mut endless = TcpStream::connect(server.address()).unwrap();
    let mut rng = Rng::new(1);
    let noise: Vec<u8> = (0..20_000).map(|_| rng.below(256) as u8).collect();
    let _ = endless.write_all(&noise);
    let start = Instant::now();
    golden.check(&mut server, "/visits");
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    drop((silent, endless));
}

/// A supervisor that is hurt while it starts an engine may leave behind a child that
/// holds everything it held: the port, and the line on which it told what happens.
#[test]
fn nobody_waits_for_a_child_that_a_supervisor_left_behind() {
    let program = script("messy", "/bin/sleep 77 &");
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut server = Server::start(&program, Mirrored::NAME, port).unwrap();
    let mut golden = Golden::new();
    let start = Instant::now();
    let mut reports = Vec::new();
    while start.elapsed() < Duration::from_secs(4) {
        golden.check(&mut server, "/visits");
        std::thread::sleep(Duration::from_millis(5));
        reports.extend(server.reports());
    }
    assert!(reports.len() >= 2, "supervisors come and go: {reports:?}");
    assert!(reports.iter().all(|r| matches!(r, Report::Replaced(_))), "{reports:?}");
    drop(server);
    std::fs::remove_file(&program).unwrap();
}

/// A program that is not a server at all must not hang or fill up its owner.
#[test]
fn a_program_that_only_talks_nonsense_is_given_up() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let start = Instant::now();
    assert!(Server::start("/usr/bin/yes".as_ref(), Mirrored::NAME, port).is_err());
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn nothing_is_left_behind() {
    let mut server = server();
    server.ask(&get("/")).unwrap();
    let folder = server.folder().to_path_buf();
    let processes: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "pid"))
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect();
    assert_eq!(processes.len(), 3);
    assert!(processes.iter().all(|p| is_running(p)));
    drop(server);
    assert!(!folder.exists());
    let until = Instant::now() + Duration::from_secs(5);
    while processes.iter().any(|p| is_running(p)) {
        assert!(Instant::now() < until, "engines are still running");
        std::thread::sleep(Duration::from_millis(20));
    }
}
