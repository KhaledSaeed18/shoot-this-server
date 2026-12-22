# Results

Measured on an Apple M4, except where noted. The first two experiments can be repeated exactly from
their seed. The third destroys real processes, and where a process keeps things
in memory is up to the operating system, so its counts differ a little each time.

```bash
cargo run --release -p sts-lab -- campaign
cargo run --release -p sts-lab -- siege
cargo run --release -p sts-lab -- wreck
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
| 1 | 2000 | 99.2% | 0 | 0 | 16 | 1 | 0 of 40000 | 0 |
| 10 | 2000 | 93.8% | 5 | 0 | 115 | 5 | 0 of 40000 | 0 |
| 100 | 2000 | 51.0% | 31 | 5 | 744 | 200 | 0 of 40000 | 0 |
| 1000 | 2000 | 0.7% | 4 | 1 | 1839 | 142 | 0 of 40000 | 0 |
| 10000 | 2000 | 0.3% | 1 | 0 | 1833 | 160 | 0 of 40000 | 0 |

**Hit in its machine code and constants**

| bits flipped | trials | engine still fine | outvoted | gave up | died | silent | wrong replies | server lost |
|---|---|---|---|---|---|---|---|---|
| 1 | 2000 | 99.7% | 0 | 1 | 5 | 0 | 0 of 40000 | 0 |
| 10 | 2000 | 95.2% | 6 | 8 | 79 | 4 | 0 of 40000 | 0 |
| 100 | 2000 | 59.7% | 36 | 68 | 650 | 53 | 0 of 40000 | 0 |
| 1000 | 2000 | 1.8% | 21 | 27 | 1760 | 155 | 0 of 40000 | 0 |
| 10000 | 2000 | 0.9% | 3 | 11 | 1778 | 190 | 0 of 40000 | 0 |

One flip in a process rarely matters: most of what a process uses is read once or
never again. That is why the arena, where half of all flips are fatal, is the
harder test per bit, and why a wreck uses 10,000.

Rebuilding an engine took 1.7 ms typically and at most 8.3 ms in 99 of 100 cases.

The next table copies the live range: 10,000 flips anywhere in one engine every
50 requests, and damage left to hide until that engine's turn to be renewed.

| server | wrecks | requests | wrong replies | server lost | lost per wreck, 95% |
|---|---|---|---|---|---|
| one engine, no protection | 500 | 25000 | 4 | 500 | 99.24% to 100.00% |
| one engine, repairs itself | 500 | 25000 | 2 | 500 | 99.24% to 100.00% |
| three engines | 10000 | 500000 | 0 | 0 | 0.00% to 0.04% |

The same experiment on Linux on Intel gave the same picture: another 30,000 wrecks
and 900,000 requests, with no wrong reply and no lost server.

The middle row is why voting is needed. Self-repairing memory does not help when
the process that does the repairing is destroyed, and wrong pages went out before
it fell.

## 4. What does protection cost?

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
request has to travel to the engines and back:

| mirrored memory, run by | requests/s | time per request |
|---|---|---|
| this process | 384,000 | 3 µs |
| one engine process | 74,000 | 14 µs |
| three that must agree | 57,000 | 18 µs |

Most of that is the trip to another process. Asking three instead of one adds
only about 4 µs, because they work at the same time.

## What these results do not show

- The supervisor is trusted and was never hit. See
  [what is protected](PROTECTION.md).
- Engines were wrecked one at a time, though damage could pile up. Losing two in
  the same request is covered by tests, and losing all three loses the server.
- Hits are independent single-bit flips. Real radiation can flip neighbouring
  bits together, which was not tested.
- The twenty test requests are simple, and were chosen by the author.
