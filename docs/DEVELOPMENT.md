# Development

## Building and testing

The workspace needs Rust 1.89 or newer and has no external dependencies.

```bash
cargo build --release
cargo test --release
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

Use the release profile for tests. They start real processes with real time limits.

| Tests | Covers |
|---|---|
| Unit tests in each crate | Encodings, instruction set, assembler, protocol, proofs, statistics |
| [`sts-crew/tests/crew.rs`](../crates/sts-crew/tests/crew.rs) | Voting, replacement, state transfer, idempotence |
| [`sts-crew/tests/server.rs`](../crates/sts-crew/tests/server.rs) | The complete server, including one test for most of the [defects found](RESULTS.md#defects-found) |
| [`sts-gun/tests/cage.rs`](../crates/sts-gun/tests/cage.rs) | The system-call sandbox |
| [`sts-live/tests/range.rs`](../crates/sts-live/tests/range.rs) | The live range |

## Experiments

```bash
cargo run --release -p sts-lab -- <campaign|siege|wreck|topple|bench> [--trials N] [--seed N]
```

`wreck` and `topple` exit with an error if a server with three engines sends a wrong reply
or is lost, so they also serve as regression tests.

## Continuous integration

| Workflow | Trigger | Content |
|---|---|---|
| [`ci`](../.github/workflows/ci.yml) | Push to `main`, pull request | Format, lints, tests, and `wreck` and `topple` with 500 trials, on Linux x86-64, Linux ARM64 and macOS x86-64 |
| [`container`](../.github/workflows/container.yml) | Push that changes the code or the image | Builds the image and attacks it for a minute |
| [`experiments`](../.github/workflows/experiments.yml) | Manual | `wreck`, `topple` and `bench` at full size on both Linux architectures |

To repeat the published numbers:

```bash
gh workflow run experiments -f trials=20000 -f seed=1
```

The tables appear in the summary of the run. The workflow raises the kernel's
connection-tracking limit first, because the experiments open more connections than the
default allows.

## Conventions

- Unsafe code is denied in the whole workspace. The exceptions are `sts-gun`, whose purpose
  is to corrupt memory, and the one call that fires it.
- The watchdog (`outside.rs`, `nest.rs`) is the trusted computing base. Every line added
  there weakens the claim, so logic belongs in the supervisor or the engines if they can be
  prevented from doing harm.
- A supervisor must not gain the power to end an engine, to compute the digest of a state,
  or to create keys. [The fault model](FAULT_MODEL.md#what-an-untrusted-supervisor-cannot-do)
  explains why.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org).

## Debugging

- **A process ends with `SIGSYS` on Linux.** The sandbox stopped a system call. The kernel
  logs its number: `sudo dmesg | grep type=1326`. A new version of the standard library may
  need another entry in [`cage.rs`](../crates/sts-gun/src/cage.rs).
- **The processes of a running server** share a folder named `sts-<pid>-<n>` in the
  temporary directory. It holds the sockets, process numbers and recorded histories.

## Known issues

- **No cleanup on signals.** If the host program is stopped with Ctrl-C or `SIGTERM`, its
  engines end by themselves within about 30 seconds, but its folders stay in the temporary
  directory. They are small and can be deleted.
- **Orphaned processes.** If the host program is killed instead of ending normally, a
  supervisor that was wrecked just before can survive it and use a full CPU core. Its
  command line may be corrupted too, so search by executable instead of by name. On macOS:
  `lsof -t target/release/sts-lab`. In a container this cannot happen, because all
  processes end with the first one.
- **macOS on x86-64.** One flip in a process destroys engines far more often there than on
  the other platforms. The injector itself may be the cause. This has not been
  investigated. The published results use only Linux.
- **macOS on ARM64 is not covered by CI**, because hosted runners were often unavailable.
  The tests were run on such a machine during development.

## Possible next steps

1. Deploy a public instance of the live range, following [the hosting guide](HOSTING.md).
2. Aim the search at other moments, for example several processes in quick succession.
3. Add faults that affect neighbouring bits.
4. Reduce the watchdog further, or protect it with the same techniques.
