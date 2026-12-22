# Results

Measured on an Apple M4, except where noted. The first two experiments can be
repeated exactly from their seed. The next two destroy real processes, and where a
process keeps things in memory is up to the operating system, so their counts
differ a little each time.

```bash
cargo run --release -p sts-lab -- campaign
cargo run --release -p sts-lab -- siege
cargo run --release -p sts-lab -- wreck
cargo run --release -p sts-lab -- topple
cargo run --release -p sts-lab -- bench
```

## The four memories

| Memory | What it stores | Size | First combination of hits that can break it |
|---|---|---|---|
| `plain` | One copy | 1.00x | Any one hit |
| `secded` | One copy, plus 8 check bits per 32 data bits | 1.25x | Two hits in the same word |
| `voted` | Three copies, majority vote on every bit | 3.00x | The same bit in two copies |
| `mirrored` | Two copies, each with check bits | 2.50x | Four hits on the same word |

Mirroring memory that already has error correction is an old idea in server
hardware. Nothing here claims to have invented it.

## 1. What does one random hit do?

About half of all single hits break the unprotected server, and most of those
make it send a wrong reply without noticing. No single hit broke a protected one.

"Hidden" means every reply was right but the memory ended up different.
"Failed" counts wrong replies, crashes and hangs.

10000 runs per row, seed 1. Each run: 20 requests, 6000 instructions, one flip.

**Hit while working**

| memory | bits | no effect | hidden | wrong reply | crash | hang | failed (95% range) |
|---|---|---|---|---|---|---|---|
| plain | 12224 | 615 | 4264 | 4042 | 1052 | 27 | 51.21% (50.23 to 52.19) |
| secded | 15280 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |
| voted | 36672 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |
| mirrored | 30560 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |

Where the plain server was hit:

| region | hits | no effect | hidden | wrong reply | crash | hang | failed |
|---|---|---|---|---|---|---|---|
| cpu | 469 | 313 | 27 | 33 | 96 | 0 | 28% |
| code | 3707 | 0 | 1697 | 1055 | 928 | 27 | 54% |
| text | 4559 | 0 | 1636 | 2923 | 0 | 0 | 64% |
| state | 179 | 71 | 92 | 16 | 0 | 0 | 9% |
| request | 834 | 210 | 610 | 14 | 0 | 0 | 2% |
| stack | 219 | 21 | 169 | 1 | 28 | 0 | 13% |
| padding | 33 | 0 | 33 | 0 | 0 | 0 | 0% |

**Hit while waiting**

| memory | bits | no effect | hidden | wrong reply | crash | hang | failed (95% range) |
|---|---|---|---|---|---|---|---|
| plain | 12224 | 747 | 3058 | 5013 | 1157 | 25 | 61.95% (60.99 to 62.90) |
| secded | 15280 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |
| voted | 36672 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |
| mirrored | 30560 | 10000 | 0 | 0 | 0 | 0 | 0.00% (0.00 to 0.04) |

Where the plain server was hit:

| region | hits | no effect | hidden | wrong reply | crash | hang | failed |
|---|---|---|---|---|---|---|---|
| cpu | 469 | 349 | 32 | 11 | 77 | 0 | 19% |
| code | 3707 | 0 | 1266 | 1336 | 1080 | 25 | 66% |
| text | 4559 | 0 | 913 | 3646 | 0 | 0 | 80% |
| state | 179 | 75 | 84 | 20 | 0 | 0 | 11% |
| request | 834 | 273 | 561 | 0 | 0 | 0 | 0% |
| stack | 219 | 50 | 169 | 0 | 0 | 0 | 0% |
| padding | 33 | 0 | 33 | 0 | 0 | 0 | 0% |

Zero failures in 10,000 runs does not mean zero risk. It supports "below about
0.04%" at 95% confidence. Here there is also a proof by exhaustion: the tests hit
every single stored bit once and check that it is repaired.

These failure rates belong to this server, which wastes almost no memory. A
normal program has large areas it rarely reads, so it would survive more hits.

## 2. How long does it last under steady fire?

Fire is measured per area, so a bigger memory takes proportionally more hits.

200 sieges per row, seed 1. One request, then one repair pass, per round.
Fire is the average number of hits per round on every 1528 bytes.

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

Three things stand out:

1. **The formulas hold.** Predicted and measured numbers agree wherever the
   experiment could run. The predictions count only the smallest fatal
   combination and ignore repairs made by normal reads and writes, so real life
   is usually a little longer.
2. **Voting lies.** When three copies finally fail, about 4 in 5 failures are
   wrong replies that look fine. The wrong value simply wins the vote. The
   memories with check bits stopped instead, in every run here.
3. **Two checked copies beat three plain ones.** `mirrored` is smaller than
   `voted`, takes the same fire per area, and lasts about 200 times longer at the
   heaviest fire. At lighter fire the predicted gap grows to thousands.

"Not run" rows are predictions only. They would take too long to fail.

## 3. What if a whole engine is destroyed?

Measured on Linux on ARM, by [this workflow](../.github/workflows/experiments.yml),
because Linux lets machine code be changed while it runs.

Three engine processes run the server and vote. One of them is hit once, at a
random moment of a request. Then 20 requests follow, each compared with a server
that was never hurt.

**Hit in its data**

| bits flipped | trials | engine still fine | outvoted | gave up | died | silent | wrong replies | server lost |
|---|---|---|---|---|---|---|---|---|
| 1 | 4000 | 99.4% | 0 | 0 | 23 | 2 | 0 of 80000 | 0 |
| 10 | 4000 | 93.0% | 3 | 2 | 256 | 17 | 0 of 80000 | 0 |
| 100 | 4000 | 48.0% | 29 | 13 | 1587 | 450 | 0 of 80000 | 0 |
| 1000 | 4000 | 0.8% | 14 | 8 | 3633 | 312 | 0 of 80000 | 0 |
| 10000 | 4000 | 0.6% | 11 | 0 | 3936 | 29 | 0 of 80000 | 0 |

**Hit in its machine code and constants**

| bits flipped | trials | engine still fine | outvoted | gave up | died | silent | wrong replies | server lost |
|---|---|---|---|---|---|---|---|---|
| 1 | 4000 | 99.6% | 1 | 2 | 13 | 0 | 0 of 80000 | 0 |
| 10 | 4000 | 95.5% | 12 | 16 | 143 | 10 | 0 of 80000 | 0 |
| 100 | 4000 | 61.5% | 93 | 115 | 1164 | 167 | 0 of 80000 | 0 |
| 1000 | 4000 | 2.0% | 70 | 83 | 3457 | 311 | 0 of 80000 | 0 |
| 10000 | 4000 | 1.6% | 6 | 9 | 3825 | 98 | 0 of 80000 | 0 |

One flip in a process rarely matters: most of what a process uses is read once or
never again. That is why the arena, where half of all flips are fatal, is the
harder test per bit, and why a wreck uses 10,000.

Rebuilding an engine took 2.3ms typically, and at most 12.6ms in 99 of 100 cases.

The next table copies the live range: 10,000 flips anywhere in one engine every
50 requests, and damage left to hide until that engine's turn to be renewed.

| server | wrecks | requests | wrong replies | server lost | lost per wreck, 95% |
|---|---|---|---|---|---|
| one engine, no protection | 1000 | 50000 | 1 | 997 | 99.12% to 99.90% |
| one engine, repairs itself | 1000 | 50000 | 0 | 992 | 98.43% to 99.59% |
| three engines | 20000 | 1000000 | 0 | 0 | 0.00% to 0.02% |

The same experiment on Linux on Intel gave the same picture: another 20,000 wrecks
and 1,000,000 requests, with 0 wrong replies and 0 lost servers.

The middle row is why voting is needed. Self-repairing memory does not help when
the process that does the repairing is destroyed.

## 4. What if the supervisor is destroyed?

Every answer passes through the supervisor, so this is the harder test. Clients
talk to it over a real port. It is hit once, at a random moment of a request, and 20
requests follow. Every trial gets a new server.

**Hit in its data**

| bits flipped | trials | supervisor still fine | wrong replies | server lost | typical wait | 99.9% | longest |
|---|---|---|---|---|---|---|---|
| 1 | 4000 | 99.5% | 0 of 80000 | 0 | 412.1µs | 2.2ms | 146.8ms |
| 10 | 4000 | 95.0% | 0 of 80000 | 0 | 410.5µs | 25.2ms | 1.1s |
| 100 | 4000 | 56.9% | 0 of 80000 | 0 | 437.4µs | 111.2ms | 1.1s |
| 1000 | 4000 | 1.3% | 0 of 80000 | 0 | 437.4µs | 310.9ms | 1.1s |
| 10000 | 4000 | 0.7% | 0 of 80000 | 0 | 425.7µs | 109.8ms | 1.1s |

**Hit in its machine code and constants**

| bits flipped | trials | supervisor still fine | wrong replies | server lost | typical wait | 99.9% | longest |
|---|---|---|---|---|---|---|---|
| 1 | 4000 | 99.6% | 0 of 80000 | 0 | 409.4µs | 2.0ms | 1.0s |
| 10 | 4000 | 95.9% | 0 of 80000 | 0 | 426.1µs | 6.2ms | 1.0s |
| 100 | 4000 | 63.2% | 0 of 80000 | 1 | 431.7µs | 143.8ms | 4.2s |
| 1000 | 4000 | 2.9% | 0 of 80000 | 0 | 461.2µs | 506.3ms | 1.3s |
| 10000 | 4000 | 1.5% | 0 of 80000 | 0 | 483.2µs | 503.8ms | 1.1s |

**Hit while it takes over**

The weakest moment is the start, when a supervisor looks for the engines and learns
their state. Here one supervisor is ended, and the next is hit as soon as its gun is
ready. Fewer flips are used here, because one that dies at once does no harm.

| bits flipped | trials | supervisors replaced | wrong replies | server lost | typical wait | 99.9% | longest |
|---|---|---|---|---|---|---|---|
| 30 | 5000 | 4332 | 0 of 30000 | 0 | 537.1µs | 1.0s | 1.1s |
| 100 | 5000 | 4155 | 0 of 30000 | 0 | 555.9µs | 1.0s | 2.1s |
| 300 | 5000 | 5125 | 0 of 30000 | 1 | 576.2µs | 1.0s | 1.2s |
| 1000 | 5000 | 7499 | 0 of 30000 | 0 | 939.2µs | 1.0s | 1.2s |

**Everything at once**

Then the live range again, but now any of the four processes is wrecked every 50
requests:

| wrecks | supervisors replaced | engines replaced | requests | wrong replies | server lost | typical wait | 99.9% | longest |
|---|---|---|---|---|---|---|---|---|
| 20000 | 5056 | 14920 | 1000000 | 0 | 0 | 518.3µs | 142.6ms | 1.1s |

On Linux on Intel, another 20,000 wrecks and 1,000,000 requests also gave no wrong
reply and no lost server.

Most requests notice nothing. A wreck costs a few milliseconds if the process
dies. The long waits come from supervisors that hang instead: they get one second
before they are replaced.

### What went wrong on the way

The first version of this looked finished: it passed its tests and survived thousands
of wrecks. Larger runs then found these, one by one:

| What happened | How often | Why | What changed |
|---|---|---|---|
| A wrong page went out | 1 in 700 wrecks | Letters flipped while the answer passed through the supervisor | Two engines must vouch for each answer, and the outside checks it |
| A visit was counted twice | 3 in 60 test runs | The damaged supervisor lost the key of a question and made up its own | It can no longer make keys or seals |
| Memory was lost, with three healthy engines | 7 in 32,000 wrecks | One supervisor left a time limit on the socket that all of them share, so no successor could wait for a caller | The outside cleans the socket |
| A wrong page, vouched for by two engines | 1 in 2.7 million requests | The supervisor spoiled the state and then fingerprinted it, and all engines loaded it | Only the engine that made a state may fingerprint it |
| The watchdog waited forever | Once | A ruined supervisor left a child behind that held the line open | Supervisors end with all their children |
| Memory was lost, with three healthy engines, again | 1 in 20,000 wrecks | A supervisor was hit while it looked for the engines, believed that there were none, and started a new server | Only the outside may decide that. Aimed at that moment, the old version failed 10 times in 24,000, and the new one 2 times in 40,000 |
| Memory was lost on several servers at once | 7 in one run | The experiment made more connections than Linux remembers, everything stalled, and the watchdog blamed the engines | It gives up engines only for their own fault |

### Still open

A damaged supervisor can still, very rarely, cost the server its memory. A search
aimed at the two weakest spots (100 flips in its machine code, and 30 or 100 flips
while it takes over) lost 17 servers in 720,000 trials, and one more gave a wrong
page, which showed a visit counter that had started again. The tables above show
the same problem: a few of their rows are not zero.

The engines' own notes show supervisors that replaced engine after engine. The
likely repair is to take that power away: only the outside would end an engine, and
only when a newer one in its place has the state. This is not built yet.

### A mistake in the experiment

One mistake was in the experiment itself. A gun is part of the process that it
destroys, and a broken one kept missing while it seemed to work. Its engine looked
immortal, and made unprotected servers look better than they are. Now every gun
fires only once.

## 5. What does protection cost?

These numbers are speed measurements, so they vary. They are ranges over five
runs on a laptop that was busy with other programs.

| memory | slowdown | one repair pass over the whole server |
|---|---|---|
| `plain` | 1x | nothing to repair |
| `secded` | 1.8x to 2.1x | about 0.5 µs |
| `voted` | 1.4x to 2.1x | about 0.05 µs |
| `mirrored` | 2.0x to 2.6x | about 0.8 µs |

The check bits first covered 64 data bits, as in memory hardware, and that made
`mirrored` 3.2x slower. This machine reads and writes 32 bits at a time, so each
access checked data nobody had asked for. Matching the two sizes cost 0.25x more
memory and removed roughly a third of the running time.

Voting between processes costs far more than checking memory, because every
request has to travel to the engines and back. On Linux on ARM:

| mirrored memory, run by | requests/s | time per request |
|---|---|---|
| this process | 254776 | 4 µs |
| one engine process | 32805 | 30 µs |
| three that must agree | 22757 | 44 µs |

Most of that is the trip to another process. Asking three engines instead of one
costs less than the trip itself, because they work at the same time.

## What these results do not show

- The outside, a watchdog that holds the port and checks the proofs, is trusted and
  was never hit. See [what is protected](PROTECTION.md).
- Processes were wrecked one at a time, though damage could pile up. Losing the
  supervisor and two engines together is covered by a test. Losing all three
  engines loses the memory.
- Hits are independent single-bit flips. Real radiation can flip neighbouring
  bits together, which was not tested.
- The twenty test requests are simple, and were chosen by the author.
