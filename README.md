# Shoot this server

A web server that keeps answering while you flip random bits in its memory, or
destroy any of the four processes that run it.

The whole server lives in one small block of memory called the arena: its
machine code, registers, stack, page text and counters. Every bit of it can be
hit while it runs. Three engine processes each run their own copy, and a fourth,
the supervisor, compares every answer and rebuilds whichever engine breaks. If the
supervisor breaks, the next one takes over. The same server without protection
takes the same fire, so you can see what the protection is worth.

![The live page. The unprotected server is down, because its only engine was destroyed. The protected one has taken 190 hits, shows yellow patches where it repaired itself, has just rebuilt its third engine in 6 ms, replaced a wrecked supervisor in 3 ms, and still works.](docs/range.jpg)

## Open the range

You need [Rust](https://rustup.rs). There are no other dependencies.

```bash
cargo run --release -p sts-live
```

Then open <http://localhost:7070> and shoot. You pull the trigger; the server
picks where each shot lands.

## What happens when you shoot it

| Memory | Size | One random hit | Requests answered under steady fire |
|---|---|---|---|
| Plain, like a normal program | 1x | Breaks it 51% of the time | 0.1 |
| Check bits | 1.25x | Repaired | 7 |
| Three copies and a vote | 3x | Repaired | 87 |
| Two copies with check bits | 2.5x | Repaired | **17,792** |

Steady fire here means eight hits per request on every 1,528 bytes, with one
repair pass after each request. The last row is about 2 to 2.6 times slower than
plain memory. [All results, and how to repeat them](docs/RESULTS.md).

The surprise is how they fail. When three copies finally lose, they usually
**lie**: the damaged value wins the vote and a wrong page goes out. The memories
with check bits noticed the damage and stopped, in every run.

## What happens when you wreck a process

Wrecking flips 10,000 random bits in everything one process is using: its stacks,
its heap, its libraries and, on Linux, the machine code it is running. Here one
process was wrecked every 50 requests:

| Server | What was wrecked | Wrecks | Wrong replies | Server lost |
|---|---|---|---|---|
| One engine, no protection | the engine | 1,000 | 35 | 996 times |
| One engine with self-repairing memory | the engine | 1,000 | 1 | 995 times |
| **Three engines and a supervisor** | any of the four | 20,000 | **0 in 1,000,000** | **0** |

A new engine takes over in about 2 ms. Even two engines lost in the same request
do no harm: an 8-byte fingerprint of the last agreed state is kept, so a single
survivor can prove that its state is the right one.

A damaged supervisor cannot cheat either. It passes answers on, but each needs
proofs from two engines, and those are checked outside. It lives for one second
anyway, and leaves nothing behind that the next one must believe.

## What comes next

1. **Done:** everything the program stores can be hit, and it repairs itself.
2. **Done:** three engines that check each other and rebuild one that breaks.
3. **Done:** the engines' own machine code can be hit.
4. **Done:** the supervisor can be hit too. Only a small watchdog and the operating
   system are out of reach.
5. A public range, where anybody can shoot.

## What is here

| Path | What it is |
|---|---|
| [`site/site.asm`](site/site.asm) | The server that gets shot, in its own small assembly language |
| [`crates/sts-core`](crates/sts-core) | The arena, the virtual machine, the assembler and the trusted host |
| [`crates/sts-crew`](crates/sts-crew) | The engine processes, the supervisor that compares and rebuilds them, and the watchdog that replaces the supervisor |
| [`crates/sts-gun`](crates/sts-gun) | Finds and flips bits anywhere in its own process. All unsafe code is here, apart from the one call to it |
| [`crates/sts-lab`](crates/sts-lab) | Experiments that fire at the server and count what happens |
| [`crates/sts-live`](crates/sts-live) | The live page, the trigger and the trusted front door |

## Repeat the experiments

```bash
cargo run --release -p sts-lab -- campaign
cargo run --release -p sts-lab -- wreck
cargo run --release -p sts-lab -- topple
cargo test --release
```

`wreck` destroys engines, `topple` destroys the supervisor and then any process.

To put a range of your own on the internet, see [the hosting guide](docs/HOSTING.md).

## What this does not claim

A watchdog of about 550 lines is trusted: it holds the port, starts the next
supervisor, checks the proofs and ends old engines. It cannot be hit, and it is not protected. A
damaged supervisor can still, very rarely, leave the server silent: it gave
[no answer for ten seconds, 2 times in 1,020,000 aimed hits](docs/RESULTS.md#still-open). Losing
all three engines at the same moment loses the server's memory. And all engines run
the same program, so this protects against damage, not against bugs.
[The full list of what is trusted](docs/PROTECTION.md).

Neither self-repairing programs nor voting computers are a new idea. In
[a 2006 study](https://pg.ucsd.edu/publications/inference-for-data-structure-repair_ISSTA-2006.pdf),
a running game often repaired itself while a hired team corrupted its memory.

## Licence

Apache-2.0
