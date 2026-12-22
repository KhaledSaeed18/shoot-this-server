//! Runs the range with real engines and shoots at them.

use std::net::IpAddr;
use std::path::Path;
use sts_core::host::get;
use sts_core::site::SITE;
use sts_core::{Mirrored, Plain, Rng};
use sts_live::contestant::{Contestant, Health};
use sts_live::range::{Answer, Range, Side, Victim};

fn program() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_sts-live"))
}

fn unprotected() -> Contestant<Plain> {
    Contestant::bare("x", program()).unwrap()
}

fn protected() -> Contestant<Mirrored> {
    Contestant::guarded("x", program()).unwrap()
}

#[test]
fn plain_breaks_shows_it_and_comes_back() {
    let mut rng = Rng::new(1);
    let mut c = unprotected();
    let mut rounds = 0;
    while *c.health() == Health::Fine {
        c.shoot(&mut rng);
        c.ask(&get("/"), true);
        c.settle();
        rounds += 1;
        assert!(rounds < 1000, "plain memory should not last");
    }
    assert!(c.update().contains("\"broken\":1"));
    for _ in 0..500 {
        c.settle();
    }
    assert_eq!(*c.health(), Health::Fine);
    assert!(c.update().contains("\"fresh\":true"));
    assert!(matches!(c.ask(&get("/"), true), Some(Ok(_))));
    assert!(c.update().contains("Still here"));
    assert!(c.update().contains("\"shown\":null"), "unchanged text is not sent again");
}

#[test]
fn a_wreck_stops_the_one_and_not_the_other() {
    let mut rng = Rng::new(3);
    let (mut one, mut three) = (unprotected(), protected());
    for _ in 0..20 {
        one.wreck(&mut rng);
        three.wreck(&mut rng);
        for _ in 0..10 {
            one.ask(&get("/visits"), true);
            assert!(matches!(three.ask(&get("/visits"), true), Some(Ok(_))));
            one.settle();
            three.settle();
        }
    }
    assert!(one.update().contains("Its only engine was destroyed."));
    let update = three.update();
    assert!(update.contains("\"broken\":0") && update.contains("\"answered\":200"), "{update}");
    assert!(!update.contains("\"rebuilt\":0"), "{update}");
}

#[test]
fn wrecking_the_supervisor_stops_nothing() {
    let mut rng = Rng::new(4);
    let mut c = protected();
    for _ in 0..20 {
        c.wreck_supervisor(&mut rng);
        for _ in 0..5 {
            let answer = c.ask(&get("/visits"), true);
            if !matches!(answer, Some(Ok(_))) {
                panic!("{:?}, {}", c.health().clone(), c.update());
            }
            c.settle();
        }
    }
    let update = c.update();
    assert!(update.contains("\"broken\":0") && update.contains("\"answered\":100"), "{update}");
    assert!(!update.contains("\"supervisors\":0"), "{update}");
    assert!(!update.contains("\"supervisor\":null"), "{update}");
}

#[test]
fn three_engines_take_their_share_of_hits_and_stay_fine() {
    let mut rng = Rng::new(1);
    let mut c = protected();
    for _ in 0..1_000 {
        c.shoot(&mut rng);
        assert!(matches!(c.ask(&get("/visits"), true), Some(Ok(_))));
        c.settle();
    }
    let update = c.update();
    let hits = update.split("\"hits\":").nth(1).and_then(|s| s.split(',').next()).unwrap();
    assert!((7_400..7_600).contains(&hits.parse().unwrap()), "7.5 hits a shot, got {hits}");
    assert!(update.contains("\"broken\":0"));
    assert_eq!(update.matches("\"damaged\":[]").count(), 3, "all repaired");
}

#[test]
fn a_page_that_joins_between_updates_sees_no_false_damage() {
    let mut c = protected();
    c.update();
    c.ask(&get("/visits"), true);
    assert_eq!(c.snapshot().matches("\"damaged\":[]").count(), 3);
    // Now and then the engine is renewed in between, and the damage goes with it.
    let seen = (0..10).any(|_| {
        c.hit(1, 9 * 8);
        c.update().contains("\"damaged\":[9]") && c.snapshot().contains("\"damaged\":[9]")
    });
    assert!(seen);
}

#[test]
fn the_layout_covers_every_byte_of_an_engine() {
    let layout = protected().layout();
    assert_eq!(layout.matches("check").count(), 2);
    let numbers = layout.split(|c: char| !c.is_ascii_digit());
    let total: usize = numbers.filter_map(|n| n.parse::<usize>().ok()).sum();
    assert_eq!(total, SITE.image.len() * 5 / 2);
}

#[test]
fn shots_reach_both_servers_and_the_audience() {
    let range = Range::new(program()).unwrap();
    let visitor = IpAddr::from([127, 0, 0, 1]);
    let (first, updates) = range.watch().unwrap();
    assert!(first.contains("\"start\":[") && first.contains("\"watching\":1"));
    assert_eq!(range.shoot(visitor, 1000), 50, "one visitor is limited");
    assert!(range.wreck(visitor, Victim::Engine));
    assert!(!range.wreck(visitor, Victim::Supervisor), "one process a second");
    for _ in 0..20 {
        range.round(&get("/"));
    }
    range.broadcast();
    let update = updates.try_recv().unwrap();
    assert!(update.contains("\"shots\":50,"), "{update}");
    assert!(matches!(
        range.ask(visitor, &Side::Protected, &get("/")),
        Answer::Reply(reply) if reply.starts_with(b"HTTP/1.1 200 OK")
    ));
}

#[test]
fn a_page_that_stops_reading_is_dropped() {
    let range = Range::new(program()).unwrap();
    let (_, stuck) = range.watch().unwrap();
    for _ in 0..30 {
        range.broadcast();
    }
    assert!(range.watch().unwrap().0.contains("\"watching\":1,"), "only the new one is left");
    drop(stuck);
}
