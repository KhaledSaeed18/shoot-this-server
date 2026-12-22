# Shoot this server

A web server that keeps answering while you flip random bits in its memory.

The whole server lives in one small block of memory called the arena: its
machine code, registers, stack, page text and counters. Every bit of it can be
hit while it runs. An identical twin without protection takes the same fire, so
you can see what the protection is worth.

**Status:** early. The server runs; the measurements and the live page are next.

## What is here

| Path | What it is |
|---|---|
| [`site/site.asm`](site/site.asm) | The server that gets shot, in its own small assembly language |
| [`crates/sts-core`](crates/sts-core) | The arena, the virtual machine, the assembler and the trusted host |

## Run the checks

```bash
cargo test --release
```

## What this does not claim

The interpreter that runs the program is trusted: it cannot be hit yet, and it
is not protected. Self-repairing programs are not a new idea either. In
[a 2006 study](https://pg.ucsd.edu/publications/inference-for-data-structure-repair_ISSTA-2006.pdf),
a running game often repaired itself while a hired team corrupted its memory.

## Licence

Apache-2.0
