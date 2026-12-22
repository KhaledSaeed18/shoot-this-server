# Shoot this server

A web server that keeps answering while you flip random bits in its memory.

The whole server lives in one small block of memory called the arena: its
machine code, registers, stack, page text and counters. Every bit of it can be
hit while it runs. An identical twin without protection takes the same fire, so
you can see what the protection is worth.

![Two memory maps after 14 shots. The unprotected server is down and full of holes. The protected one has taken 32 hits, shows yellow patches where it repaired itself, and still works.](docs/range.jpg)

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

## What comes next

1. **Done:** everything the program stores can be hit, and it repairs itself.
2. Three interpreters that check each other and rebuild one that breaks.
3. The interpreter's own machine code can be hit.
4. Everything can be hit except the operating system and an outside restart timer.

Steps 3 and 4 are research, and some hits will always win.

## What is here

| Path | What it is |
|---|---|
| [`site/site.asm`](site/site.asm) | The server that gets shot, in its own small assembly language |
| [`crates/sts-core`](crates/sts-core) | The arena, the virtual machine, the assembler and the trusted host |
| [`crates/sts-lab`](crates/sts-lab) | Experiments that fire at the server and count what happens |
| [`crates/sts-live`](crates/sts-live) | The live page, the trigger and the trusted front door |

## Repeat the experiments

```bash
cargo run --release -p sts-lab -- campaign
cargo test --release
```

## What this does not claim

The interpreter that runs the program is trusted: it cannot be hit yet, and it
is not protected. [The full list of what is trusted](docs/PROTECTION.md).

Self-repairing programs are not a new idea either. In
[a 2006 study](https://pg.ucsd.edu/publications/inference-for-data-structure-repair_ISSTA-2006.pdf),
a running game often repaired itself while a hired team corrupted its memory.

## Licence

Apache-2.0
