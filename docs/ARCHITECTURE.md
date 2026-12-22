# Architecture

This document describes how the server is built and how it recovers. What may fail and
what is trusted is defined in [the fault model](FAULT_MODEL.md). Measurements are in
[the results](RESULTS.md).

## Overview

The protected server is a program for a small virtual machine, run by three engine
processes behind a supervisor process. A watchdog, which is a library inside the
hosting program, owns the port and everything that must not fail.

| Component | Process | Lifetime | Trusted | Source |
|---|---|---|---|---|
| Engine (three) | own process each | replaced in turn, one per second | no | [`engine.rs`](../crates/sts-crew/src/engine.rs) |
| Supervisor | own process | at most about one second | no | [`supervisor.rs`](../crates/sts-crew/src/supervisor.rs), [`serve.rs`](../crates/sts-crew/src/serve.rs) |
| Watchdog | thread of the host program | as long as the server | yes | [`outside.rs`](../crates/sts-crew/src/outside.rs), [`nest.rs`](../crates/sts-crew/src/nest.rs) |

All processes run the same executable. A program that uses `sts-crew` calls
`run_if_asked` first in `main`; it turns the process into an engine or a supervisor when
the command line says so, and otherwise returns at once.

`sts-crew` can be used in two ways:

- `Server` is the complete design above.
- `Crew` keeps the supervisor inside the calling program, which must then be trusted.
  The unprotected server of the live range is a `Crew` with one engine and plain memory.

## The arena and the virtual machine

The served program and all of its data live in one block of 1,528 bytes:

| Region | Bytes | Contents |
|---|---|---|
| `cpu` | 72 | Sixteen 32-bit registers, program counter, stack pointer |
| `code` | 572 | Instructions |
| `text` | 696 | Pages, headers, route names |
| `state` | 24 | The visit counter, and room for formatting numbers |
| `request` | 128 | The request being answered |
| `stack` | 32 | Return addresses and saved registers |

The remaining 4 bytes are padding between regions.

The machine is a 32-bit load/store design with 31 instructions of four bytes each: one
opcode and three operand bytes. Two of them, `recv` and `send`, are the only way to
reach the outside. Opcode 0 is invalid, so that execution running into cleared memory
stops. Unused operand bits are ignored rather than rejected, because rejecting them
would make damaged programs crash more often and flatter the protected memory.

[`step`](../crates/sts-core/src/vm.rs) executes one instruction as a function of the
arena alone. Registers and program counter are read from the arena and written back, so
between two instructions there is no copy of the program's state that a fault could miss.

The host stops a request after 100,000 instructions or 4,096 bytes of reply. Invalid
instructions, bad addresses, division by zero and uncorrectable damage raise a trap.

## Memory encodings

Four implementations of one [`Memory`](../crates/sts-core/src/memory/mod.rs) trait store
the arena. The program cannot tell them apart.

| Encoding | Stored per 32-bit word | Overhead | On read |
|---|---|---|---|
| `plain` | one copy | 1.00x | returned as it is |
| `secded` | one copy and 8 check bits | 1.25x | corrects one flip, detects two |
| `voted` | three copies | 3.00x | bitwise majority, repairs the minority |
| `mirrored` | two copies with 8 check bits each | 2.50x | checks copy 0, falls back to copy 1 |

The check bits are a Hsiao (40,32) code: every data column has odd weight, so any double
flip produces a non-zero syndrome of even weight and is recognised as uncorrectable. The
32 columns come from a random search for the set that triple flips deceive least often.
They miscorrect 2,732 of the 9,880 possible triple flips in a word (28%), against 56% for
the first 32 suitable columns in counting order.

The code covers 32 data bits, not the 64 usual in hardware, because the machine reads and
writes 32 bits at a time. With 64-bit words every access checked data nobody had asked
for, and `mirrored` was 3.2x slower than `plain` instead of 2.0x to 2.6x.

`mirrored` resolves a mismatch in this order: a clean copy beats a corrected one, two
equal corrected copies are accepted, a corrected copy beats an uncorrectable one, and
anything else traps. No combination of fewer than four flips in one word can break it.

A scrub pass over the whole arena follows every request, so that damage in data nobody
reads cannot accumulate.

## Protocol

### Transport

Each engine owns two Unix sockets in a private folder (mode 0700): `.line` for orders
from the supervisor, and `.gun` for the fault injector. A message is a one-byte kind, a
32-bit sequence number, a 32-bit length and a body of at most 64 KiB, little-endian.
Both sides treat the other as damaged and check every length before use.

| Order | Effect |
|---|---|
| `ASK` | Answer one sealed request |
| `LOAD` | Adopt a state; accepted once, by an engine that has none |
| `STATE` | Return the current state |
| `BEFORE` | Return the state before the last request |

No order can stop, reset or freeze an engine that has a state. A single flipped bit in a
supervisor can turn one order into another and send it to all three engines, so harmful
orders do not exist on this line.

### Seals, histories and proofs

The supervisor carries every message but is not trusted, so requests and replies are
protected end to end. `H` is 64-bit FNV-1a.

| Value | Definition | Purpose |
|---|---|---|
| Seal | `H(key, request)` | Binds a request to its key. Engines refuse a mismatch. |
| History | `h' = H(h, seal)` | Identifies all requests a server has answered, in order. |
| Proof | `H(place, h', reply)` | An engine's statement that it gave this reply at this history. |

The watchdog chooses the key, computes the seal and follows the history by itself, since
it knows every request it sent. A reply reaches it with two proofs in a `Proof` header.
It accepts the reply only if both hold for the expected history and come from different
engines, and only if two engines that it can find itself have recorded that history.

If earlier requests were never answered, the watchdog cannot know whether they were
applied. It then tracks every possible history, up to 64 of them, until the next accepted
reply leaves one.

The key also makes requests idempotent. An engine that receives the last request again
returns the stored reply and changes nothing, so a retry after a lost reply does not
count a visit twice.

### State transfer

An encoded state contains the history, the seal and reply of the last request, the arena
image and a digest over all of it. Only the engine that produced a state computes the
digest. The supervisor passes states on unchanged, and an engine refuses one whose digest
does not fit.

Each engine keeps its current state and the one before the last request, and writes its
history to an 8-byte `.note` file before it sends a reply. The supervisor records the
digest of the last agreed state in a file named `agreed`.

## Life of a request

1. The watchdog assigns a key, seals the request and sends it to the port.
2. The supervisor accepts the connection and sends `ASK` to all three engines.
3. Each engine checks the seal, runs the program, scrubs the arena, records the new
   history and returns its status, state digest, reply and proof.
4. The supervisor needs two identical answers, apart from the proof. Once it has them,
   the third engine gets 100 ms more.
5. It records the agreed digest and returns the reply with two proofs.
6. The watchdog verifies the proofs, removes them and hands over the reply.
7. The supervisor replaces every engine that disagreed, trapped, died or stayed silent.

## Recovery

| Event | Reaction |
|---|---|
| One engine fails | The other two answer. A new engine loads the agreed state, typically in about 2 ms. |
| Two engines fail during one request | No majority. The state before the request is recovered from any single engine that can match the recorded digest, all engines are rebuilt from it, and the request is asked again. |
| The supervisor dies | The next one starts at once and adopts the engines. Clients wait in the listen queue, because the watchdog holds the port. |
| The supervisor hangs | Replaced after one second without an answer, or after five seconds if nobody asks. |
| The supervisor returns an invalid reply | The proofs do not verify. It is replaced, and the request is asked again with the same key. |
| All engines are lost | A new server starts with an empty state, and the watchdog reports it. |

### Renewal

Damage can hide in code or data that is used only during recovery. Each supervisor ends
after about one second, and before it ends it replaces one healthy engine, chosen in
turn. Latent damage disappears with the old process, and the handover path is exercised
every second instead of only in an emergency.

### Adoption

A new supervisor connects to the engines it finds in the folder and asks for their
states. A majority is accepted as it is. Without one, a state is accepted if its digest
matches the `agreed` file, first among the current states and then among the previous
ones. If neither works, it reports that it can do nothing and ends.

### Choosing survivors

Supervisors start engines but never end them. Between two supervisors, the watchdog
keeps at most one engine per place: the newest one that accepts connections and whose
note contains a possible history. All others are ended.

The watchdog discards the state only if no engine is left, or if at least four
supervisors have reported the engines unusable and more than two seconds have passed
without a valid reply. If supervisors fail in any other way, for example because the
whole computer stalls, it waits for 60 seconds.

### Shared resources

Whatever outlives a supervisor could carry damage to the next one, so the watchdog
restores it before every start:

- It resets blocking mode and timeouts on the listening sockets. These settings belong to
  the socket, which all supervisors share.
- It calls `listen` again and compares the address, and rebinds the port if a supervisor
  has shut it down.
- Each supervisor leads its own process group. The watchdog kills the whole group and
  waits for it, so a child that was forked but has not become an engine goes too. An
  engine leaves the group as its first action.

## Timing

| Parameter | Value |
|---|---|
| Supervisor lifetime | 1 s, limited to 5 s by the watchdog |
| Engine renewal | one per second, so each engine lives for about 3 s |
| Supervisor waits for a majority | 300 ms |
| Extra time for a slow third engine | 100 ms |
| Watchdog waits for a reply | 1 s per attempt, 10 s in all |
| An engine without orders ends itself | after 30 s |

## Sandbox

Damaged machine code can issue any system call, so on Linux both kinds of process give up
rights through seccomp before they take work:

- **Engines** use an allow list of 23 calls: memory management, thread synchronisation,
  I/O on open descriptors, `accept4` and exit. Any other call ends the process.
- **Supervisors** must start processes, so they use a deny list: signalling and tracing
  processes, removing, renaming and truncating files, mounting, `shutdown`, and creating
  sockets other than Unix sockets.

macOS has no equivalent that is cheap enough. Its sandbox takes 9 ms to enter and adds
about 3 MB of memory that is never used, which would distort the experiments.

## The fault injector

[`sts-gun`](../crates/sts-gun) runs inside the process it damages. It lists the pages
that are present and private, and flips uniformly chosen bits in them:

- **Linux:** `/proc/self/maps` and `/proc/self/pagemap` find the pages, and
  `/proc/self/mem` changes read-only ones, including machine code. Such a page becomes a
  private copy, and the file on disk is not touched.
- **macOS:** Mach region queries and `mincore` find written pages. Code is not a target,
  because the system ends a process that executes a modified page of signed code.

Reserved but unused pages are excluded, since hits there would have no effect and make the
survivor look stronger. The injector can damage itself, so each one fires only once. A
second hit on the same engine kills the process instead.

This crate contains all unsafe code, except for the one call that fires it.

## The live range

`sts-live` runs the protected and the unprotected server side by side at 50 requests per
second and streams their state to the browser.

| Request | Effect |
|---|---|
| `GET /` | The page |
| `GET /events` | State changes as server-sent events, ten per second |
| `GET /protected/…`, `GET /unprotected/…` | Passes the request on to one of the servers |
| `POST /shoot?n=N` | Fires up to `N` single-bit shots at both |
| `POST /wreck/engine`, `POST /wreck/supervisor` | Destroys one process |
| `GET /healthz` | Liveness of the range itself |

Each server has an undamaged twin that computes the expected reply. A reply that differs
is blocked with status 502 instead of being corrected. Rate limits are token buckets, per
address and in total; [the hosting guide](HOSTING.md#capacity) lists them.
