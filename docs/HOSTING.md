# Putting the range on the internet

The range is one program with one port. It needs a **real Linux machine or
container that keeps running**: a small virtual server, or a service that runs
containers all the time.

Serverless platforms do not fit, because the server lives in memory between
requests. Neither do platforms that only imitate Linux, such as gVisor: the
engines need `/proc/self/mem` and `/proc/self/pagemap`. If something is missing
the program says so and does not start.

## Run it

```bash
docker build -t range .
```

```bash
docker run -d --name range --restart unless-stopped -p 7070:7070 \
  --read-only --tmpfs /tmp:size=16m --cap-drop ALL \
  --security-opt no-new-privileges --memory 256m --pids-limit 700 range
```

These limits are not decoration. The processes in there get destroyed on
purpose, all day. Each has already given up most of its rights by itself, and
this holds the rest. Do not put anything else in the same container.

[A workflow](../.github/workflows/container.yml) builds the container with exactly
these limits and attacks it for a minute after every change.

## Behind a proxy

Most hosts put a proxy in front, which also takes care of HTTPS. Then add
`--behind-proxy` at the end of the command. Visitors are limited by address, and
without it all of them would look like one.

Do **not** add it when visitors reach the port directly. Then anybody could
pretend to be somebody else by sending an `X-Forwarded-For` header.

The proxy must pass on `/events` as it comes, without collecting it first. That is
how the page stays live.

## What it stands

One visitor may fire 20 shots a second, everybody together 100, and one process
is wrecked per second at most. It serves up to 600 connections, of which 400 may
be open pages.
