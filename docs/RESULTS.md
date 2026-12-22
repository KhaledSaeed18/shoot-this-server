# Results

Measured on an Apple M4. Every table except the last can be repeated exactly
from its seed:

```bash
cargo run --release -p sts-lab -- campaign
cargo run --release -p sts-lab -- siege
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

## 3. What does protection cost?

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

## What these results do not show

- The interpreter is trusted and was never hit. See
  [what is protected](PROTECTION.md).
- Hits are independent single-bit flips. Real radiation can flip neighbouring
  bits together, which was not tested.
- The twenty test requests are simple, and were chosen by the author.
