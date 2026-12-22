//! Hurts every process of a server on a real port, the supervisor included.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};
use sts_core::host::get;
use sts_core::site::SITE;
use sts_core::{Memory, Mirrored, Outcome, Plain, Rng, serve};
use sts_crew::{Part, Report, Server, Target, check, seal};

fn server() -> Server {
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    Server::start(env!("CARGO_BIN_EXE_sts-engine").as_ref(), Mirrored::NAME, port).unwrap()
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

#[test]
fn a_supervisor_that_is_ruined_is_replaced() {
    let (mut server, mut golden) = (server(), Golden::new());
    let mut shooter = server.shooter();
    for round in 0..40 {
        golden.check(&mut server, "/visits");
        shooter.aim(Target::Supervisor);
        shooter.fire_all(Target::Supervisor, Part::Data, round, 20_000);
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
    let call = |headers: &str| {
        let mut line = TcpStream::connect(address).unwrap();
        write!(line, "GET /visits HTTP/1.1\r\nHost: x\r\n{headers}\r\n").unwrap();
        let mut reply = Vec::new();
        line.read_to_end(&mut reply).unwrap();
        reply
    };
    let visit = |key: u64| {
        let seal = seal(key, b"GET /visits HTTP/1.1\r\n\r\n");
        let reply = call(&format!("idempotency-KEY: {key}\r\nSeal: {seal}\r\n"));
        check(seal, &reply).expect("two engines vouch for it")
    };
    let first = visit(5);
    assert_eq!(visit(5), first);
    // Without a seal, or with a wrong one, nothing happens.
    for _ in 0..10 {
        for headers in ["", "Idempotency-Key: 6\r\n", "Idempotency-Key: 6\r\nSeal: 6\r\n"] {
            assert_eq!(call(headers), b"");
        }
    }
    let second = String::from_utf8(visit(6)).unwrap();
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
