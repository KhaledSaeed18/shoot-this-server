# What is protected, and what is trusted

A claim about surviving damage is only as good as its list of exceptions. This
is the list.

There are two kinds of fire. A **shot** flips a few bits of the arena, the memory
drawn on the page. A **wreck** flips thousands of bits anywhere in the process
that runs it.

## Can be shot

Everything the program inside the machine uses, in one block of 1,528 bytes:

| Region | Bytes | Holds |
|---|---|---|
| `cpu` | 72 | 16 registers, program counter, stack pointer |
| `code` | 572 | The server's instructions |
| `text` | 696 | Pages, headers, route names |
| `state` | 24 | The visit counter and space for writing numbers |
| `request` | 128 | The request being answered |
| `stack` | 32 | Return addresses |

Spare copies and check bits can be hit too. They are part of the target, and a
memory with more of them takes more hits.

The interpreter keeps nothing between two instructions. It is a function without
a state of its own, [`step`](../crates/sts-core/src/vm.rs), so there is no hidden
place where the program is safe.

## Can be wrecked

An engine is a whole process: the interpreter, the arena, and everything the
language and the system need to run them. A wreck picks random bits from every
page that process has written, about 800 KB on macOS:

- the stacks of both its threads, with every working value and return address
- the heap, including the allocator's own records and the arena
- the writable data of the program and of every system library it uses

Only written pages count. Processes reserve large empty areas, and shots into
those would do nothing except make the survivor look tough.

## How an engine is replaced

Every request goes to three engines. Each answers with its reply and a
fingerprint of its whole state. The supervisor passes on what at least two agree
on, then removes any engine that disagreed, gave up, died, or went silent. A new
process starts from the state the others agree on.

Damage can also hide, in a place no request has needed yet. So a healthy engine
is replaced every second too, each in its turn, and hidden damage goes with it.

Each engine keeps the `mirrored` memory. Plain memory would be smaller, but then
one shot could damage two engines at once, and two is too many.

## Cannot be hit yet

| Trusted part | Why it matters |
|---|---|
| The engines' machine code and constants | They sit in read-only pages, and a wreck only reaches writable ones |
| The supervisor: about 300 lines that compare and replace engines | It decides which answer is right |
| Process start, and the line each engine talks over | A new engine must load the right state; it is checked by fingerprint |
| The operating system and the hardware | Out of reach for a normal program |

Two more limits:

- **Two engines at the same moment is too many.** The server is then lost, says
  so, and starts again with an empty memory.
- **All engines run the same program.** A bug in it would hit all three alike, and
  they would agree on the wrong answer. This protects against damage, not bugs.

So the honest claim today is: **any one of the three processes running this
server can be destroyed at any moment, and every bit of its arena can be hit; it
repairs both. The supervisor and the machine code are trusted and cannot be
hit.**

## The live range

The page adds more trusted parts: the process that fires the shots, and a front
door that passes on a server's reply. The rules it follows:

- **Visitors choose when to shoot, never where.** A random address is noise; a
  chosen one is an attack.
- **Wrong replies are blocked, not corrected.** Each server has a copy that is
  never shot, and a reply goes out only if it matches. Blocked replies are
  reported as blocked, because quietly fixing them would be cheating.
- **Visitors cannot put text on other people's screens.** Only the range's own
  requests are shown on the page.
- **Fire is limited**, per visitor and in total. The limit matters: twice the fire
  shortens the life of a protected arena about sixteen times. Only one engine can
  be wrecked per second.
- **Both servers get the same treatment.** One shot covers the same area on each,
  so the protected one, which is 7.5 times bigger, takes 7.5 hits on average. A
  wreck ruins one engine of each server; the unprotected one has only one.

An engine that runs with ruined memory could in theory do anything its user
account may do. Run a public range in a container that holds nothing else.
