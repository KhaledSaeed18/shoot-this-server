# Fault model

This document defines which faults the server is built to survive, which parts are
trusted, and which cases are not covered. The mechanisms are described in
[the architecture](ARCHITECTURE.md).

## Faults

All faults are transient single-bit flips at uniformly random positions, injected while
the server works. Two kinds are distinguished:

| | Shot | Wreck |
|---|---|---|
| Target | The arena of one engine | The whole address space in use by one process |
| Size | One to a few bits | 10,000 bits in the experiments and the live range |
| Expected damage | One word | The process fails almost every time |
| Handled by | Memory encoding, scrubbing | Voting, replacement, proofs |

### What a shot can hit

Every stored bit of the arena: registers, program counter, stack pointer, code, text,
counters, request buffer and stack. Redundant copies and check bits are part of the
target, so an encoding with more redundancy takes proportionally more hits.

### What a wreck can hit

Every private page that an engine or supervisor process has in use, usually one to a few
megabytes:

- the stacks of all threads, including spilled registers and return addresses
- the heap, including the allocator's metadata and, in an engine, the arena
- writable data of the program and of every system library
- on Linux, the machine code and constants of the program and its libraries

macOS terminates a process that executes a modified page of signed code, so code is a
target only on Linux.

## Trusted computing base

| Component | Size | Consequence of a fault |
|---|---|---|
| Watchdog: port, supervisor lifecycle, proof verification, choice of surviving engines | about 550 lines | The server stops, or accepts a wrong reply |
| Process-control wrappers in [`quiet.rs`](../crates/sts-gun/src/quiet.rs) | about 80 lines | As above |
| Operating system, hardware, Rust standard library as used by the watchdog | – | Out of scope |

Line counts exclude comments, blank lines and tests. The watchdog runs as a thread of the
hosting program, so that program must be trusted as a whole.

The watchdog does not know what a correct reply is and never sees the server's state. It
knows only which requests it sent. It has one dangerous power, which is to start again
with an empty state, and [strict conditions](ARCHITECTURE.md#choosing-survivors) for
using it.

The live range adds two trusted parts: the code that fires the shots, and the web front
end with its undamaged twins.

## Guarantees

Under this fault model the design aims for the following:

> Any one of the four processes, including its machine code, can be destroyed at any
> moment, and any bit of an engine's arena can be flipped, without a wrong reply, a lost
> or repeated state change, or the loss of the server's state.

It also tolerates two engines lost in the same request, and the supervisor lost together
with two engines. Tests cover both cases.

These are design goals backed by [experiments](RESULTS.md), not by a formal proof. In
1,440,000 hits aimed at the weakest points of the final version no violation was
observed.

## What an untrusted supervisor cannot do

Every message passes through the supervisor, so each kind of damage it could cause needs
its own countermeasure:

| It cannot | Because |
|---|---|
| Invent or alter a reply | A reply needs valid proofs from two different engines. |
| Pass off another server as this one | Proofs depend on the history of all requests, which the watchdog computes itself. |
| Spread a damaged state | The digest of a state is computed only by the engine that produced it, and checked by the engine that loads it. |
| Apply a request twice | Requests are sealed with a key, and engines recognise the last one. |
| Harm the engines by a wrong order | No order can stop, reset or freeze an engine that has a state. |
| Continue with engines that only it can reach | The watchdog accepts a reply only if it finds two engines itself that recorded it. |
| Choose which engine survives | Only the watchdog ends engines, guided by their recorded histories. |
| Discard the state | Only the watchdog decides whether to begin a new server or to continue. |
| Damage shared sockets for its successor | The watchdog resets, reopens and if necessary rebinds them before every start. |
| Leave a hung copy of itself behind | Its process group is killed with it. An engine leaves the group as its first action. |

Most of these rules were added after an experiment violated them.
[The results](RESULTS.md#defects-found) document each case.

## Not covered

- **Simultaneous loss of all three engines.** The server restarts with an empty state and
  reports it.
- **Common-mode failures.** All engines run the same program, so a software bug affects
  them alike and the vote confirms the wrong result.
- **Malicious faults.** Seals and proofs use FNV-1a, a checksum without a secret. Random
  damage has a negligible chance of producing a valid one. Somebody who chooses the bits
  could compute it.
- **Correlated upsets.** Flips are independent. Real radiation can flip neighbouring bits
  together, which was not tested. Four flips in the right places of one word can break
  `mirrored` memory.
- **Faults in the trusted computing base, the kernel, CPU registers or caches.** The
  injector reaches only memory that is mapped into the target process.
- **Persistent storage.** The state exists only in memory, and does not survive a restart
  of the host program or the computer.
- **Death of the host program.** If it is killed, a supervisor that was wrecked just
  before may no longer notice that it is orphaned.
  [Known issues](DEVELOPMENT.md#known-issues) explains how to find such a process.

## Rules of the live range

- **Visitors choose when to shoot, never where.** A random address is a fault; a chosen
  one is an attack.
- **Wrong replies are blocked, not corrected.** The page reports them as blocked.
- **Visitor text is never shown to others.** The page displays only the range's own
  requests.
- **Fire is limited**, per visitor and in total. The mean life of a `mirrored` arena falls
  with the fourth power of the fire rate, so twice the fire shortens it about sixteen
  times.
- **Both servers get the same treatment.** A shot covers the same area on each. The
  protected one stores 7.5 times as much, and takes 7.5 hits on average. A wreck of an
  engine destroys one engine of each server. The unprotected server has no supervisor.
