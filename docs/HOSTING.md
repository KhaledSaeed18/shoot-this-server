# Hosting the live range

The live range is a single executable with one TCP port and no external storage. This
guide covers running it on a public address.

## Requirements

- **Linux on x86-64 or ARM64, with a real kernel.** The processes need
  `/proc/self/pagemap`, a writable `/proc/self/mem` and seccomp filters. Environments that
  emulate the Linux interface, such as gVisor, do not provide all of them. If something is
  missing, the program reports it and does not start.
- **A process that runs continuously.** The server's state exists only in memory, so
  serverless platforms are not suitable.
- **256 MB of memory** is enough with the limits below.

A small virtual server, or a container service that runs real containers, meets all three.

## Running the container

```bash
docker build -t range .
```

```bash
docker run -d --name range --restart unless-stopped -p 7070:7070 \
  --read-only --tmpfs /tmp:size=16m --cap-drop ALL \
  --security-opt no-new-privileges --memory 256m --pids-limit 700 range
```

| Option | Reason |
|---|---|
| `--read-only`, `--tmpfs /tmp:size=16m` | The processes need only a small folder for sockets and notes |
| `--cap-drop ALL`, `no-new-privileges` | No component needs privileges |
| `--memory`, `--pids-limit` | Contain a ruined process that allocates or forks without end |

These limits matter. Processes in this container are corrupted on purpose, and corrupted
machine code can attempt anything. [The sandbox](ARCHITECTURE.md#sandbox) is the first
barrier and the container the second. Do not run anything else in the same container.

[The container workflow](../.github/workflows/container.yml) builds the image, starts it
with exactly these options and attacks it for a minute after every change to the code.

## Options

| Option | Default | Meaning |
|---|---|---|
| `--listen ADDRESS` | `127.0.0.1:7070` | Address and port. The container uses `0.0.0.0:7070`. |
| `--behind-proxy` | off | Take the visitor's address from `X-Forwarded-For` |

## Reverse proxy

The range speaks plain HTTP, so a proxy in front of it should terminate TLS.

- Pass `--behind-proxy` **only** if every request comes through a proxy that sets
  `X-Forwarded-For`. The range uses the last address in that header. Without the option,
  all visitors behind a proxy share one rate limit. With it but without a proxy, anybody
  can forge the address.
- Do not buffer `/events`. It is a long-lived stream of server-sent events, sent with
  `X-Accel-Buffering: no`.
- Use `GET /healthz` as the health check. It reports on the range itself, not on the two
  servers, which are expected to fail.

## Capacity

| Limit | Per visitor | In total |
|---|---|---|
| Shots per second | 20, bursts of 50 | 100, bursts of 200 |
| Shots per request | 25 | – |
| Wrecked processes per second | 0.5, bursts of 2 | 1 |
| Requests to the servers per second | 5, bursts of 20 | – |
| Open event streams | – | 400 |
| Open connections | – | 600 |

The total fire rate is a safety margin, not only a protection against load. The mean life
of the protected memory falls with the fourth power of the fire rate, so ten times the fire
would shorten it ten thousand times.
