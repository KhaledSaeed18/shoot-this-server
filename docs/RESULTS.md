# Results

This document reports how the server behaves under the faults defined in
[the fault model](FAULT_MODEL.md), what the protection costs, and which defects the
experiments found.

## Method

| Experiment | Question | Command |
|---|---|---|
| [Campaign](#1-single-hits-in-the-arena) | What does one random flip in the arena do? | `sts-lab campaign` |
| [Siege](#2-steady-fire) | How long does each encoding last under steady fire? | `sts-lab siege` |
| [Wreck](#3-destroyed-engines) | What if an engine process is destroyed? | `sts-lab wreck` |
| [Topple](#4-destroyed-supervisor) | What if the supervisor, or any process, is destroyed? | `sts-lab topple` |
| [Bench](#5-cost) | What does the protection cost? | `sts-lab bench` |

Run them with `cargo run --release -p sts-lab -- <experiment>`. The options `--trials N`
and `--seed N` change the size and the seed.

- **Workload.** A fixed list of 20 requests: the home page, the visit counter, prime
  tests, an unknown path, a malformed number and an unsupported method.
- **Oracle.** Every reply is compared byte for byte with that of an undamaged server that
  received the same requests.
- **Wrong reply** means that a client received a reply that differs. **Server lost** means
  that the state was lost, or that no valid reply arrived within the time limit.
- **Intervals** are 95% Wilson score intervals for proportions, and 95% intervals of the
  mean otherwise.
- **Reproducibility.** Campaign and siege are deterministic for a given seed. Wreck and
  topple destroy real processes whose memory layout is chosen by the operating system, so
  their counts vary slightly.
- **Platforms.** Campaign, siege and the encoding overheads were measured on an Apple M4.
  Everything that involves processes ran on GitHub-hosted Linux machines, ARM64 and
  x86-64, through [the experiments workflow](../.github/workflows/experiments.yml),
  because only Linux exposes machine code to the faults. Tables show ARM64 unless noted.

## 1. Single hits in the arena

Each run starts a new server, plays the 20 requests (6,000 instructions), flips one
uniformly chosen stored bit and classifies the result by the first effect that a client
could notice. "Hidden" means that every reply was right but the final memory differs.
"Failed" counts wrong replies, crashes and hangs. 10,000 runs per row, seed 1.

**Hit between two instructions of a request**

| memory | bits | no effect | hidden | wrong reply | crash | hang | failed (95% range) |
|---|---|---|---|---|---|---|---|
| plain | 12224 | 615 | 4264 | 4042 | 1052 | 27 | 51.21% (50.23 to 52.19) |
| secded | 15280 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |
| voted | 36672 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |
| mirrored | 30560 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |

Unprotected server, by region:

| region | hits | no effect | hidden | wrong reply | crash | hang | failed |
|---|---|---|---|---|---|---|---|
| cpu | 469 | 313 | 27 | 33 | 96 | 0 | 28% |
| code | 3707 | 0 | 1697 | 1055 | 928 | 27 | 54% |
| text | 4559 | 0 | 1636 | 2923 | 0 | 0 | 64% |
| state | 179 | 71 | 92 | 16 | 0 | 0 | 9% |
| request | 834 | 210 | 610 | 14 | 0 | 0 | 2% |
| stack | 219 | 21 | 169 | 1 | 28 | 0 | 13% |
| padding | 33 | 0 | 33 | 0 | 0 | 0 | 0% |

**Hit while waiting for a request**

| memory | bits | no effect | hidden | wrong reply | crash | hang | failed (95% range) |
|---|---|---|---|---|---|---|---|
| plain | 12224 | 747 | 3058 | 5013 | 1157 | 25 | 61.95% (60.99 to 62.90) |
| secded | 15280 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |
| voted | 36672 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |
| mirrored | 30560 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |

Unprotected server, by region:

| region | hits | no effect | hidden | wrong reply | crash | hang | failed |
|---|---|---|---|---|---|---|---|
| cpu | 469 | 349 | 32 | 11 | 77 | 0 | 19% |
| code | 3707 | 0 | 1266 | 1336 | 1080 | 25 | 66% |
| text | 4559 | 0 | 913 | 3646 | 0 | 0 | 80% |
| state | 179 | 75 | 84 | 20 | 0 | 0 | 11% |
| request | 834 | 273 | 561 | 0 | 0 | 0 | 0% |
| stack | 219 | 50 | 169 | 0 | 0 | 0 | 0% |
| padding | 33 | 0 | 33 | 0 | 0 | 0 | 0% |

About half of all single flips break the unprotected server, and most of those produce a
wrong reply rather than a crash. No single flip broke an encoded arena. The statistical
bound of 0.04% is not needed here: a test flips every stored bit once and verifies that
it is repaired.

The failure rate is specific to this server, whose arena contains almost no unused
memory. A typical program reads much of its memory rarely, and would survive more hits.

## 2. Steady fire

Hits arrive as a Poisson process while the server works, and one scrub pass follows each
request. The rate is defined per area, so a larger encoding takes proportionally more
hits. "Fire" is the mean number of hits per round on every 1,528 bytes. 200 sieges per
row, seed 1.

| memory | fire | hits per round | predicted requests to damage | requests to damage | requests to failure | lied | stopped |
|---|---|---|---|---|---|---|---|
| plain | 1 | 1.00 | - | 0.6 ± 0.1 | 2.1 ± 0.3 | 78% | 22% |
| secded | 1 | 1.25 | 489 | 551 ± 68 | 551 ± 68 | 0% | 100% |
| voted | 1 | 3.00 | 4075 | 5305 ± 708 | 6942 ± 881 | 84% | 16% |
| mirrored | 1 | 2.50 | 66727466 | not run | not run | - | - |
| plain | 4 | 4.00 | - | 0.0 ± 0.0 | 0.4 ± 0.1 | 68% | 32% |
| secded | 4 | 5.00 | 31 | 35.2 ± 5.1 | 35.2 ± 5.1 | 0% | 100% |
| voted | 4 | 12.00 | 255 | 278 ± 38 | 350 ± 45 | 86% | 14% |
| mirrored | 4 | 10.00 | 260654 | not run | not run | - | - |
| plain | 8 | 8.00 | - | 0.0 ± 0.0 | 0.1 ± 0.0 | 66% | 34% |
| secded | 8 | 10.00 | 8 | 6.9 ± 1.0 | 6.9 ± 1.0 | 0% | 100% |
| voted | 8 | 24.00 | 64 | 64.1 ± 8.2 | 87.0 ± 11.8 | 80% | 20% |
| mirrored | 8 | 20.00 | 16291 | 17716 ± 2283 | 17792 ± 2278 | 0% | 100% |

The predicted values count only the smallest fatal combination of hits. With *W* words and
*λ* hits per bit and round, the expected number of requests until damage is:

| Encoding | Smallest fatal combination | Expected requests |
|---|---|---|
| `secded` | two hits in one 40-bit word | 1 / (W · (40λ)² / 2) |
| `voted` | the same bit in two of three copies | 1 / (W · 96λ²) |
| `mirrored` | two hits in each copy, or three deceptive hits in one and one in the other | 1 / (W · (40λ)⁴ · (1/4 + p/3)) |

Here *p* = 0.277 is the share of triple flips that the code mistakes for a single one.
Rows with a prediction above 100,000 requests were not run.

1. **The model holds.** Prediction and measurement agree wherever the experiment could
   run. Measured values tend to be slightly higher, because normal reads and writes also
   repair damage.
2. **Majority voting fails silently.** About four in five failures of `voted` are wrong
   replies. The encodings with check bits stopped in every run.
3. **Two checked copies outlast three plain ones.** `mirrored` is smaller than `voted` and
   lasts about 200 times longer at the heaviest fire. The predicted gap grows to more than
   10,000 times at the lightest.

## 3. Destroyed engines

Three engines vote, and the supervisor is part of the trusted test program. One engine is
hit once at a random moment of a request, and 20 requests are checked. The columns from
"outvoted" to "silent" say how the supervisor noticed the damage.

**Data: stacks, heap, writable library data**

| bits flipped | trials | engine still fine | outvoted | gave up | died | silent | wrong replies | server lost |
|---|---|---|---|---|---|---|---|---|
| 1 | 4000 | 99.5% | 1 | 0 | 20 | 1 | 0 of 80000 | 0 |
| 10 | 4000 | 93.1% | 9 | 1 | 250 | 16 | 0 of 80000 | 0 |
| 100 | 4000 | 48.1% | 70 | 10 | 1625 | 371 | 0 of 80000 | 0 |
| 1000 | 4000 | 0.4% | 33 | 8 | 3676 | 265 | 0 of 80000 | 0 |
| 10000 | 4000 | 0.5% | 15 | 0 | 3921 | 44 | 0 of 80000 | 0 |

**Machine code and constants**

| bits flipped | trials | engine still fine | outvoted | gave up | died | silent | wrong replies | server lost |
|---|---|---|---|---|---|---|---|---|
| 1 | 4000 | 99.7% | 0 | 0 | 10 | 2 | 0 of 80000 | 0 |
| 10 | 4000 | 95.4% | 17 | 12 | 151 | 4 | 0 of 80000 | 0 |
| 100 | 4000 | 61.8% | 113 | 112 | 1162 | 142 | 0 of 80000 | 0 |
| 1000 | 4000 | 2.3% | 98 | 72 | 3469 | 270 | 0 of 80000 | 0 |
| 10000 | 4000 | 1.8% | 11 | 19 | 3818 | 82 | 0 of 80000 | 0 |

A single flip in a process rarely matters, because most of what a process has mapped is
read once or never again. This is why a wreck uses 10,000 flips, and why the arena is the
harder test per bit.

Replacing an engine took 2.3 ms in the median and 12.6 ms at the 99th percentile.

**Repeated wrecks.** One engine is wrecked every 50 requests with 10,000 flips anywhere in
the process. Damage that does not show stays until the engine is renewed.

| server | wrecks | requests | wrong replies | server lost | lost per wreck, 95% |
|---|---|---|---|---|---|
| one engine, no protection | 1000 | 50000 | 5 | 996 | 98.98% to 99.84% |
| one engine, repairs itself | 1000 | 50000 | 0 | 995 | 98.83% to 99.79% |
| three engines | 20000 | 1000000 | 0 | 0 | 0.00% to 0.02% |

On x86-64, another 20,000 wrecks and 1,000,000 requests gave 0 wrong replies and 0 lost
servers. The second row shows why redundant processes are needed: self-repairing memory
does not help when the process that performs the repair is destroyed.

## 4. Destroyed supervisor

This is the complete server on a real port. The supervisor is hit once at a random moment
of a request, and 20 requests are checked. Every trial uses a new server.

**Data: stacks, heap, writable library data**

| bits flipped | trials | supervisor still fine | wrong replies | server lost | typical wait | 99.9% | longest |
|---|---|---|---|---|---|---|---|
| 1 | 4000 | 99.3% | 0 of 80000 | 0 | 444.4µs | 2.9ms | 1.0s |
| 10 | 4000 | 95.8% | 0 of 80000 | 0 | 439.2µs | 23.7ms | 1.0s |
| 100 | 4000 | 57.0% | 0 of 80000 | 0 | 479.8µs | 113.7ms | 1.1s |
| 1000 | 4000 | 1.4% | 0 of 80000 | 0 | 464.9µs | 135.3ms | 1.1s |
| 10000 | 4000 | 0.6% | 0 of 80000 | 0 | 448.0µs | 107.9ms | 1.1s |

**Machine code and constants**

| bits flipped | trials | supervisor still fine | wrong replies | server lost | typical wait | 99.9% | longest |
|---|---|---|---|---|---|---|---|
| 1 | 4000 | 99.5% | 0 of 80000 | 0 | 442.9µs | 2.0ms | 120.2ms |
| 10 | 4000 | 95.9% | 0 of 80000 | 0 | 436.9µs | 12.2ms | 1.1s |
| 100 | 4000 | 64.5% | 0 of 80000 | 0 | 421.5µs | 128.8ms | 3.0s |
| 1000 | 4000 | 3.2% | 0 of 80000 | 0 | 440.1µs | 505.7ms | 1.1s |
| 10000 | 4000 | 1.8% | 0 of 80000 | 0 | 467.8µs | 247.4ms | 1.1s |

**During takeover.** The most vulnerable moment is the start, when a supervisor finds the
engines and learns their state. Here one supervisor is ended, and its successor is hit as
soon as its injector is ready. The numbers of flips are lower, because a supervisor that
dies at once does no harm.

| bits flipped | trials | supervisors replaced | wrong replies | server lost | typical wait | 99.9% | longest |
|---|---|---|---|---|---|---|---|
| 30 | 5000 | 4715 | 0 of 30000 | 0 | 541.9µs | 1.0s | 1.1s |
| 100 | 5000 | 5387 | 0 of 30000 | 0 | 504.2µs | 1.0s | 1.3s |
| 300 | 5000 | 5474 | 0 of 30000 | 0 | 456.7µs | 1.0s | 2.1s |
| 1000 | 5000 | 8849 | 0 of 30000 | 0 | 821.3µs | 1.0s | 1.1s |

**Any process.** The conditions of the live range: one of the four processes, chosen at
random, is wrecked every 50 requests.

| wrecks | supervisors replaced | engines replaced | requests | wrong replies | server lost | typical wait | 99.9% | longest |
|---|---|---|---|---|---|---|---|---|
| 20000 | 5056 | 14888 | 1000000 | 0 | 0 | 458.7µs | 135.3ms | 1.1s |

On x86-64, another 20,000 wrecks and 1,000,000 requests gave 0 wrong replies and 0 lost
servers.

Most requests are not affected. If the supervisor dies, the delay is a few milliseconds.
The long waits come from supervisors that hang, which are replaced after one second.

### Confidence

The tables above are too small to show the rarest failures. A separate search therefore
concentrated on the weakest points: 100 flips in the supervisor's machine code, and 30 or
100 flips during takeover.

| Version | Aimed hits | State lost | Wrong replies | No reply for 10 s |
|---|---|---|---|---|
| Before the search | 720,000 | 17 | 1 | not counted separately |
| Only the watchdog ends engines | 720,000 | 2 | 0 | 0 |
| Process groups end together | 720,000 | 1 | 0 | 0 |
| Replies need engines that can be found | 2,100,000 | 0 | 0 | 3 |
| **Port reopened before every start (final)** | **1,440,000** | **0** | **0** | **0** |

The second version also lost 4 servers in 300,000 further hits during takeover on ARM64.

Half of the final hits ran on ARM64 and half on x86-64. No failure in 1,440,000 hits
bounds the failure rate below 1 in 480,000 for this mix of scenarios, with 95% confidence.

This is a bound, not a proof. Until the last version, every round of the search revealed
a kind of failure that nobody had predicted. More may exist in places at which nobody has
aimed.

### Defects found

The first version with an untrusted supervisor passed its tests and survived thousands of
wrecks. Larger experiments then found these defects, in this order:

| Symptom | Rate | Root cause | Correction |
|---|---|---|---|
| Wrong reply | 1 in 700 wrecks | The reply was corrupted while it passed through the supervisor | Replies carry proofs from two engines, checked by the watchdog |
| A visit counted twice | 3 in 60 test runs | A damaged supervisor lost the key of a request and made up a new one | Only the watchdog creates keys and seals |
| State lost, engines healthy | 7 in 32,000 wrecks | A supervisor set a timeout on the listening socket, which all supervisors share, so no successor could wait for connections | The watchdog resets the socket options before every start |
| Wrong reply with two valid proofs | 1 in 2.7 million requests | The supervisor corrupted a state before it computed the digest, and all engines loaded it | Only the engine that produced a state computes its digest |
| Watchdog blocked forever | once | A child of a ruined supervisor kept a pipe open | Supervisors run in a process group that is killed as a whole |
| State lost, engines healthy | 1 in 20,000 wrecks | A supervisor hit during discovery found no engines and began a new server | Only the watchdog decides whether to begin or to continue |
| State lost on several servers at once | 7 in one run | The experiment exhausted the kernel's connection-tracking table, and the watchdog blamed the engines for the stall | Engines are given up quickly only if supervisors report them as unusable |
| State lost, engines healthy | 17 in 720,000 aimed hits | A damaged supervisor replaced good engines with ones that were dead, unreachable or bound to end with it | Only the watchdog ends engines, guided by the histories they record |
| Engines healthy but unreachable | 2 in 720,000 aimed hits | A forked child of a ruined supervisor hung before it became an engine, and held the connections to all three | A child stays in the supervisor's process group until it runs as an engine |
| Engines several requests behind | 1 in 720,000 aimed hits | The supervisor worked with engines that only it could reach, and their progress was lost with it | A reply counts only if the watchdog finds two engines that recorded it |
| No reply, engines healthy | 3 in 2,100,000 aimed hits | A damaged supervisor shut down the listening socket for all | The watchdog reopens or rebinds the port before every start |

One defect was in the experiment itself. The fault injector is part of the process it
destroys, and a damaged one kept missing while it appeared to work. Its engine looked
immortal, which flattered the unprotected servers. Each injector now fires only once.

Voting alone also proved insufficient earlier in the project. In one test, 14 servers were
lost in 7,500 wrecks. In 13 of these cases one engine failed and a second could not hand
over its state, because latent damage was hiding in code that runs only during recovery.
Periodic renewal removed this failure.

## 5. Cost

Encoding overhead, as ranges over five runs on a laptop that was also running other
programs:

| Encoding | Slowdown | One scrub pass over the arena |
|---|---|---|
| `plain` | 1x | not applicable |
| `secded` | 1.8x to 2.1x | about 0.5 µs |
| `voted` | 1.4x to 2.1x | about 0.05 µs |
| `mirrored` | 2.0x to 2.6x | about 0.8 µs |

Throughput with `mirrored` memory, one request after another, with the supervisor inside
the calling program:

| Run by | ARM64, requests/s | ARM64, per request | x86-64, requests/s | x86-64, per request |
|---|---|---|---|---|
| The calling process | 191,143 | 5 µs | 186,934 | 5 µs |
| One engine process | 26,650 | 38 µs | 21,176 | 47 µs |
| Three engines and a vote | 13,385 | 75 µs | 12,623 | 79 µs |

Most of the cost is communication between processes. The cost of the second and third
engine depends on the machine: in an earlier run on x86-64 the time went only from 41 µs
to 42 µs, because the engines work in parallel.

The complete server, with an untrusted supervisor and a new TCP connection for each
request, answers in about 0.45 ms on ARM64 and 0.3 ms on x86-64 while its processes are
being wrecked.

## Threats to validity

- The watchdog is trusted and was never hit. See
  [the trusted computing base](FAULT_MODEL.md#trusted-computing-base).
- Processes were wrecked one at a time. Losing the supervisor and two engines together is
  covered by a test, not by an experiment.
- Flips are independent. Bursts that affect neighbouring bits were not tested.
- The workload is small, simple and chosen by the author.
- The Linux experiments ran on shared virtual machines, so latencies include their noise.
