# Shoot this server

[![ci](https://github.com/KhaledSaeed18/shoot-this-server/actions/workflows/ci.yml/badge.svg)](https://github.com/KhaledSaeed18/shoot-this-server/actions/workflows/ci.yml)
[![container](https://github.com/KhaledSaeed18/shoot-this-server/actions/workflows/container.yml/badge.svg)](https://github.com/KhaledSaeed18/shoot-this-server/actions/workflows/container.yml)

A fault-tolerant web server that keeps answering correctly while random bits are
flipped in its live memory, and while any one of the four processes that run it is
destroyed, including its machine code.

It is a research prototype in Rust without external dependencies. It combines
error-correcting memory, triple modular redundancy across processes, end-to-end
checksums and continuous process renewal, and it ships with the fault injector and the
experiments that measure whether they work.

![The live page. The unprotected server is down, because its only engine was destroyed. The protected one has taken 190 hits, shows yellow patches where it repaired itself, has just rebuilt its third engine in 6 ms, replaced a wrecked supervisor in 3 ms, and still works.](docs/range.jpg)

## Results

One process is wrecked every 50 requests, by flipping 10,000 random bits in its stacks,
heap, library data and machine code. Every reply is compared with that of a server that
is never hurt. Measured on Linux on ARM64:

| Configuration | Wrecked | Wrecks | Requests | Wrong replies | Server lost |
|---|---|---|---|---|---|
| One engine, plain memory | the engine | 1,000 | 50,000 | 5 | 996 |
| One engine, self-repairing memory | the engine | 1,000 | 50,000 | 0 | 995 |
| **Three engines and a supervisor** | any of the four | 20,000 | 1,000,000 | **0** | **0** |

The last row gave the same result on x86-64. A separate search aimed 1,440,000 hits at
the weakest points of the supervisor and lost no server either. That bounds the failure
rate, but [does not prove that it is zero](docs/RESULTS.md#confidence).

The memory encodings under steady fire, at eight hits per 1,528 bytes and request, with
one repair pass after each request:

| Encoding | Size | Failures after one random hit | Mean requests until failure |
|---|---|---|---|
| `plain` | 1.00x | 51% | 0.1 |
| `secded`: 8 check bits per 32 data bits | 1.25x | 0 of 10,000 | 7 |
| `voted`: three copies, bitwise majority | 3.00x | 0 of 10,000 | 87 |
| `mirrored`: two `secded` copies | 2.50x | 0 of 10,000 | **17,792** |

When `voted` finally fails, about four in five failures are silent: the wrong value wins
the vote and a wrong page goes out. The encodings with check bits stopped instead, in
every run. [All results and methods](docs/RESULTS.md).

## How it works

```mermaid
flowchart LR
    client(["Client"]) --> watchdog
    subgraph trusted ["Trusted"]
        watchdog["Watchdog<br>owns the port, seals requests,<br>checks proofs, ends processes"]
    end
    subgraph exposed ["Exposed to faults"]
        supervisor["Supervisor<br>votes and rebuilds,<br>lives one second"]
        e0["Engine 0"]
        e1["Engine 1"]
        e2["Engine 2"]
    end
    watchdog -- "sealed request" --> supervisor
    supervisor -- "reply and two proofs" --> watchdog
    supervisor <--> e0
    supervisor <--> e1
    supervisor <--> e2
```

- **Arena.** The served program runs on a small virtual machine. Its registers, code,
  page text, counters and stack all live in one block of 1,528 bytes, encoded as
  `mirrored`. The interpreter keeps no state of its own, so no part of the program is
  out of reach.
- **Engines.** Three processes each run their own copy. Every request goes to all of
  them, and an answer needs a majority on both the reply and the resulting state.
- **Supervisor.** It votes, and replaces any engine that disagrees, stops or goes
  silent, typically in about 2 ms. It is not trusted: replies carry proofs from two
  engines, which the watchdog checks, and the supervisor keeps no state worth saving.
- **Watchdog.** About 550 lines that hold the port, start a new supervisor every second,
  verify the proofs and decide which engines may live.

[The architecture](docs/ARCHITECTURE.md) describes the protocol, the state transfer and
the recovery paths. [The fault model](docs/FAULT_MODEL.md) lists what can be hit, what
is trusted and what is not covered.

## Getting started

The project needs [Rust](https://rustup.rs) 1.89 or newer on Linux or macOS, and nothing
else.

```bash
cargo run --release -p sts-live
```

This opens the live range on <http://localhost:7070>: the protected server next to an
unprotected one, both under the same fire. You choose when to shoot, and the range
chooses where each shot lands.

To repeat the experiments and run the tests:

```bash
cargo run --release -p sts-lab -- campaign   # single hits in the arena
cargo run --release -p sts-lab -- siege      # steady fire until something fails
cargo run --release -p sts-lab -- wreck      # engine processes destroyed
cargo run --release -p sts-lab -- topple     # the supervisor, then any process
cargo run --release -p sts-lab -- bench      # what the protection costs
cargo test --release
```

On macOS a process cannot change its own signed code, so only Linux exposes machine
code to the faults.

## Repository

| Path | Contents |
|---|---|
| [`site/site.asm`](site/site.asm) | The served program, in the machine's assembly language |
| [`crates/sts-core`](crates/sts-core) | Memory encodings, virtual machine, assembler |
| [`crates/sts-crew`](crates/sts-crew) | Engines, supervisor, watchdog and the protocol between them |
| [`crates/sts-gun`](crates/sts-gun) | Fault injector, system-call sandbox and process control |
| [`crates/sts-lab`](crates/sts-lab) | The experiments |
| [`crates/sts-live`](crates/sts-live) | The live range: web front end, rate limits, visualisation |

| Document | Contents |
|---|---|
| [Architecture](docs/ARCHITECTURE.md) | Components, protocol, recovery, timing |
| [Fault model](docs/FAULT_MODEL.md) | Targets, trusted computing base, guarantees, limits |
| [Results](docs/RESULTS.md) | Methods, measurements, defects found on the way |
| [Hosting](docs/HOSTING.md) | Running the live range on a public address |
| [Development](docs/DEVELOPMENT.md) | Building, testing, CI, known issues |

## Status

The four planned stages are complete: self-repairing memory, redundant engines, faults
in machine code, and a supervisor that can be destroyed. Development is paused. A public
instance of the live range was planned and has not been deployed. The
[container image](docs/HOSTING.md) for it is built and attacked in CI.

## Limits

- Losing all three engines at the same moment loses the server's state.
- All engines run the same program. The design masks random damage, not software bugs.
- Proofs and seals are checksums, not cryptographic signatures. They stop accidents, not
  an attacker who chooses which bits to flip.

## Related work

None of the building blocks is new: error-correcting and mirrored memory, triple modular
redundancy and software rejuvenation are established techniques. Programs that survive
the corruption of their own memory have been studied before, for example in
[a 2006 study of data structure repair](https://pg.ucsd.edu/publications/inference-for-data-structure-repair_ISSTA-2006.pdf),
where a running game often repaired itself while a hired team corrupted its memory.

## License

[Apache-2.0](LICENSE)
