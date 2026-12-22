# Shoot this server

A web server that keeps answering while you flip random bits in its memory, or
destroy one of the three processes that run it.

The whole server lives in one small block of memory called the arena: its
machine code, registers, stack, page text and counters. Every bit of it can be
hit while it runs. Three separate engine processes each run their own copy,
compare every answer, and rebuild whichever one breaks. The same server without
protection takes the same fire, so you can see what the protection is worth.

![Memory maps after 25 shots and one wrecked engine. The unprotected server is down and full of holes. The protected one has taken 189 hits, shows yellow patches where it repaired itself, has just rebuilt its third engine in 3 ms, and still works.](docs/range.jpg)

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

## What happens when you wreck an engine

Wrecking flips 10,000 random bits in everything one engine process is using: its
stacks, its heap, its libraries and, on Linux, the machine code it is running.
Here one engine was wrecked every 50 requests:

| Server | Engines wrecked | Wrong replies | Server lost |
|---|---|---|---|
| One engine, no protection | 500 | 4 | 500 times |
| One engine with self-repairing memory | 500 | 2 | 500 times |
| **Three engines that check each other** | 10,000 | **0 in 500,000** | **never** |

A new engine takes over in about 2 ms. Even two engines lost in the same request
do no harm: the supervisor remembers an 8-byte fingerprint of the last agreed
state, so a single survivor can prove that its state is the right one.

## What comes next

1. **Done:** everything the program stores can be hit, and it repairs itself.
2. **Done:** three engines that check each other and rebuild one that breaks.
3. **Done:** the engines' own machine code can be hit.
4. Everything can be hit except the operating system and an outside restart timer.

Step 4 is research, and some hits will always win.

## What is here

| Path | What it is |
|---|---|
| [`site/site.asm`](site/site.asm) | The server that gets shot, in its own small assembly language |
| [`crates/sts-core`](crates/sts-core) | The arena, the virtual machine, the assembler and the trusted host |
| [`crates/sts-crew`](crates/sts-crew) | The engine processes, and the supervisor that compares and rebuilds them |
| [`crates/sts-gun`](crates/sts-gun) | Finds and flips bits anywhere in its own process. All unsafe code is here, apart from the one call to it |
| [`crates/sts-lab`](crates/sts-lab) | Experiments that fire at the server and count what happens |
| [`crates/sts-live`](crates/sts-live) | The live page, the trigger and the trusted front door |

## Repeat the experiments

```bash
cargo run --release -p sts-lab -- campaign
cargo run --release -p sts-lab -- wreck
cargo test --release
```

## What this does not claim

The supervisor that compares the engines is trusted: it cannot be hit, and it is
not protected. Losing all three engines at the same moment loses the server.
[The full list of what is trusted](docs/PROTECTION.md).

Neither self-repairing programs nor voting computers are a new idea. In
[a 2006 study](https://pg.ucsd.edu/publications/inference-for-data-structure-repair_ISSTA-2006.pdf),
a running game often repaired itself while a hired team corrupted its memory.

## Licence

Apache-2.0
