//! Hurts real engine processes and checks that nobody outside can tell.

use std::time::{Duration, Instant};
use sts_core::host::get;
use sts_core::site::SITE;
use sts_core::{Memory, Mirrored, Outcome, Plain, Rng, serve};
use sts_crew::{Cause, Crew, Launcher, Lost, Part};

fn crew(memory: &'static str, engines: usize) -> Crew {
    Crew::new(Launcher {
        program: env!("CARGO_BIN_EXE_sts-engine").into(),
        memory,
        image: SITE.image.clone(),
        engines,
        patience: Duration::from_secs(2),
    })
    .unwrap()
}

/// A server that is never hurt, to compare with.
struct Golden(Plain);

impl Golden {
    fn new() -> Self {
        Golden(Plain::from_image(&SITE.image))
    }

    fn check(&mut self, crew: &mut Crew, path: &str, during: impl FnOnce(&mut Crew)) {
        let Outcome::Reply(expected) = serve(&mut self.0, &get(path)) else { panic!() };
        assert_eq!(crew.ask_during(&get(path), during), Ok(expected), "{path}");
        assert_eq!(crew.heal(), Ok(()));
    }

    /// All engines hold exactly the state they should.
    fn check_engines<M: Memory>(&self, crew: &mut Crew) {
        let clean = M::from_image(&self.0.raw()).raw();
        for (i, raw) in crew.raw().into_iter().enumerate() {
            assert!(raw.as_ref() == Some(&clean), "engine {i} differs");
        }
    }
}

fn causes(crew: &mut Crew) -> Vec<(usize, Cause)> {
    crew.take_replaced().into_iter().map(|r| (r.engine, r.cause)).collect()
}

/// A failed start is survived without a word, so it must be looked for.
#[test]
fn engines_always_start() {
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                let mut crew = crew(Mirrored::NAME, 1);
                for i in 0..500 {
                    crew.start_over().unwrap_or_else(|e| panic!("start {i}: {e}"));
                }
            });
        }
    });
}

#[test]
fn unhurt_engines_agree_and_stay() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    for path in ["/", "/visits", "/prime?n=7919", "/visits", "/nope"] {
        golden.check(&mut crew, path, |_| {});
    }
    golden.check_engines::<Mirrored>(&mut crew);
    assert_eq!(causes(&mut crew), []);
}

#[test]
fn any_one_engine_can_be_killed_in_the_middle_of_a_request() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    for i in [0, 1, 2, 2, 0] {
        golden.check(&mut crew, "/visits", |t| t.kill(i));
        // It may have answered before it died; the next request finds out.
        golden.check(&mut crew, "/visits", |_| {});
        assert_eq!(causes(&mut crew), [(i, Cause::Died)]);
        golden.check_engines::<Mirrored>(&mut crew);
    }
}

#[test]
fn a_silent_engine_is_replaced_without_a_long_wait() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    crew.freeze(0);
    let start = Instant::now();
    golden.check(&mut crew, "/visits", |_| {});
    assert!(start.elapsed() < Duration::from_millis(1500), "waited for full patience");
    assert_eq!(causes(&mut crew), [(0, Cause::Silent)]);
    golden.check_engines::<Mirrored>(&mut crew);
}

#[test]
fn damage_that_no_reply_shows_is_still_outvoted() {
    let (mut crew, mut golden) = (crew(Plain::NAME, 3), Golden::new());
    // A bit of the 404 page, while only the home page is asked for.
    crew.flip(2, &[8 * SITE.symbols["text_404"] + 1]);
    golden.check(&mut crew, "/", |_| {});
    assert_eq!(causes(&mut crew), [(2, Cause::Outvoted)]);
    golden.check_engines::<Plain>(&mut crew);
}

#[test]
fn an_engine_that_notices_its_damage_gives_up() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    // Two hits in each copy of the first word: more than one engine can repair.
    let copy = SITE.image.len() as u32 * 10;
    crew.flip(0, &[8, 9, copy + 8, copy + 9]);
    golden.check(&mut crew, "/", |_| {});
    assert_eq!(causes(&mut crew), [(0, Cause::GaveUp)]);
    golden.check_engines::<Mirrored>(&mut crew);
}

#[test]
fn a_wrecked_process_never_reaches_the_client() {
    wreck_many(Part::Data, 20_000);
}

/// Damaged machine code can do anything, including give a wrong answer that looks
/// right.
#[test]
fn ruined_machine_code_never_reaches_the_client() {
    if Part::PROGRAM_CAN_BE_HIT {
        wreck_many(Part::Program, 5_000);
        wreck_many(Part::All, 20_000);
    }
}

fn wreck_many(part: Part, flips: u32) {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    let mut rng = Rng::new(5);
    for round in 0..60 {
        let engine = rng.below(3) as usize;
        crew.aim(engine);
        golden.check(&mut crew, "/visits", |t| t.fire(engine, part, round, flips));
        for path in ["/", "/prime?n=97", "/nope", "/visits"] {
            golden.check(&mut crew, path, |_| {});
        }
    }
    let replaced = causes(&mut crew);
    assert!(
        replaced.len() > 30,
        "{flips} flips in {part:?} should usually be fatal: {}",
        replaced.len()
    );
    golden.check_engines::<Mirrored>(&mut crew);
}

#[test]
fn renewing_changes_nothing_for_the_client() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    for i in 0..4 {
        golden.check(&mut crew, "/visits", |_| {});
        assert_eq!(crew.renew(i % 3), Ok(()));
        assert_eq!(causes(&mut crew), [(i % 3, Cause::Renewed)]);
    }
    golden.check_engines::<Mirrored>(&mut crew);
}

/// One survivor is enough: the supervisor knows the fingerprint of the right
/// state, so nobody has to vote on it.
#[test]
fn two_engines_can_be_lost_in_the_same_request() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    for survivor in 0..3 {
        golden.check(&mut crew, "/visits", |_| {});
        for i in (0..3).filter(|&i| i != survivor) {
            crew.kill(i);
        }
        golden.check(&mut crew, "/visits", |_| {});
        assert_eq!(causes(&mut crew).len(), 3, "everyone went back one request");
        golden.check_engines::<Mirrored>(&mut crew);
    }
}

#[test]
fn two_arenas_can_be_ruined_in_the_same_request() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    golden.check(&mut crew, "/visits", |_| {});
    let copy = SITE.image.len() as u32 * 10;
    for i in 0..2 {
        crew.flip(i, &[8, 9, copy + 8, copy + 9]);
    }
    golden.check(&mut crew, "/visits", |_| {});
    golden.check_engines::<Mirrored>(&mut crew);
}

/// The way the server used to be lost: one engine dies, and another cannot hand
/// over the state, which nobody knew because it had never been asked to.
#[test]
fn a_failed_handover_is_survived_and_found_early() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    golden.check(&mut crew, "/visits", |_| {});
    crew.freeze(1);
    assert_eq!(crew.renew(0), Ok(()));
    assert_eq!(causes(&mut crew), [(0, Cause::Renewed), (1, Cause::Silent)]);
    golden.check(&mut crew, "/visits", |_| {});
    golden.check_engines::<Mirrored>(&mut crew);
}

/// The limit of the design. It must say so, and a new server must be able to
/// take over.
#[test]
fn losing_all_three_engines_at_once_is_noticed() {
    let (mut crew, mut golden) = (crew(Mirrored::NAME, 3), Golden::new());
    golden.check(&mut crew, "/visits", |_| {});
    for i in 0..3 {
        crew.kill(i);
    }
    assert_eq!(crew.ask(&get("/visits")), Err(Lost::NoMajority));
    assert_eq!(crew.ask(&get("/visits")), Err(Lost::NoMajority), "lost until told otherwise");
    crew.start_over().unwrap();
    Golden::new().check(&mut crew, "/visits", |_| {});
}

/// What the unprotected server runs on: its mistakes go straight to the client.
#[test]
fn a_crew_of_one_has_nobody_to_correct_it() {
    let (mut crew, mut golden) = (crew(Plain::NAME, 1), Golden::new());
    golden.check(&mut crew, "/visits", |_| {});
    crew.flip(0, &[8 * SITE.symbols["text_404"] + 1]);
    let Outcome::Reply(right) = serve(&mut golden.0, &get("/nope")) else { panic!() };
    assert_ne!(crew.ask(&get("/nope")).unwrap(), right);
    crew.kill(0);
    assert_eq!(crew.ask(&get("/")), Err(Lost::NoMajority));
}
