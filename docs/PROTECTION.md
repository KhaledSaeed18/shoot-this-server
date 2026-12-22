# What is protected, and what is trusted

A claim about surviving damage is only as good as its list of exceptions. This
is the list.

There are two kinds of fire. A **shot** flips a few bits of the arena, the memory
drawn on the page. A **wreck** flips thousands of bits anywhere in one of the
processes that run it.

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

Four processes run the protected server: three engines, and the supervisor that
compares them. Each is a whole process: its own code, and everything the language
and the system need to run it. A wreck picks random bits from every page that
process uses, usually between one and a few megabytes:

- the stacks of all its threads, with every working value and return address
- the heap, including the allocator's own records and, in an engine, the arena
- the writable data of the program and of every system library it uses
- on Linux, the machine code and constants of the program and its libraries, while
  they run

macOS ends a process as soon as it runs a page of its own code that was changed,
so there a wreck leaves code alone.

Only pages in use count. Processes reserve large empty areas, and shots into those
would do nothing except make the survivor look tough.

The gun sits in the same process, so now and then it hits itself and stops early.
An engine with a broken gun would be safe from then on, and look immortal. So each
gun fires only once: whoever survives a wreck is ended by the second.

## How an engine is replaced

Every request goes to three engines. Each answers with its reply and a
fingerprint of its whole state. The supervisor passes on what at least two agree
on, then replaces any engine that disagreed, gave up, died, or went silent.

The supervisor notes the fingerprint they agreed on. A new engine continues from
the state that matches it, and **one** surviving engine is enough to supply that
state. If a vote fails because two engines broke in the same request, everybody
goes back to the state before that request and it is asked again.

Damage can also hide, in a place no request has needed yet. So a healthy engine
is replaced every second too, each in its turn, and hidden damage goes with it.

This was not in the first design. In one test, 14 servers were lost in 7,500
wrecks, and 13 of them died the same way: one engine broke, and a second could
not hand over its state, because damage was hiding in code that only runs in an
emergency. A healthy third engine was thrown away each time, for lack of a
majority. The same runs now lose none, and the handover is practised every
second.

Each engine keeps the `mirrored` memory. Plain memory would be smaller, but then
one shot could damage two engines at once.

## How the supervisor is replaced

The supervisor keeps nothing worth saving. The engines hold the state, and they
belong to nobody: they wait at an address where the next supervisor finds them. So
a supervisor lives for one second and ends, and any damage goes with it. If it
dies before that, the next one starts at once. If it hangs, it gets one second to
answer a question, or five in all if nobody asks.

A damaged supervisor that still works is the harder case, because everything
passes through it. So it may carry things, but its word counts for nothing:

- **It cannot make up an answer.** Every question is sealed, and each engine puts a
  proof on its reply that depends on the question, the reply and the engine. An
  answer counts only with proofs from two different engines.
- **It cannot pass off another server as this one.** Every engine carries its history
  as one number, made from all the questions it has answered. The outside knows which
  questions it asked, so it knows the number. An engine that has forgotten something,
  or began again, has another one, and its proofs do not fit.
- **It cannot pass on a damaged state.** A state carries a fingerprint from the engine
  that made it, and a new engine refuses one that does not fit.
- **It cannot count a visit twice.** Every question also has a key. If it is asked
  again, because the supervisor died before the answer got out, the engines know
  the key and repeat their answer without counting again.
- **It cannot take the engines with it.** One flipped bit can turn an order into
  another, and most orders go to all three engines at once. So no order can end an
  engine, freeze it or make it forget.
- **It cannot work with engines that only it can find.** Their answers would be right,
  but everything they learned would be gone when it ends. So the outside looks for the
  engines itself. It accepts an answer only if two that it finds have noted it.
- **It cannot decide which engine goes.** It may start new engines, but they can be
  useless: loaded with nothing, impossible to find, or bound to die with it. So only
  the outside ends engines, and only between two supervisors, when it is clear who can
  live alone. Each engine notes its history before every answer. The outside reads the
  notes, and in each place it keeps a living engine whose history is right.
- **It cannot throw the memory away.** One that was hit while it looked for the engines
  may believe that there are none. So it is told whether to begin a new server or to
  go on, and only the outside decides that, after looking for the engines itself.
- **It cannot spoil anything for the next one.** All supervisors share the socket of
  the port. Settings stay on a socket, and one process can close it for all. So before
  every start the outside cleans it, and opens it again if necessary.
- **It cannot leave a ruined copy behind.** A new engine begins as a copy of the
  supervisor that starts it. If the copy hangs, it holds everything the supervisor
  held. So it ends together with that one, until it runs as an engine of its own.

So the outside has one dangerous power: it can start again with an empty memory. It
does that when no engine is left, or when several supervisors in a row report that
they can do nothing with the engines. If they fail in another way, for example
because the whole computer stalls, it leaves the engines alone for a minute.

No gap is known now. In 1,440,000 hits aimed at the weakest spots, no server was lost
and no wrong page went out. [That is a limit, not a proof](RESULTS.md#how-sure-is-this).

None of these rules was obvious from the start.
[How each was found](RESULTS.md#what-went-wrong-on-the-way).

## The cage

Damaged machine code can ask the operating system for anything. So on Linux each
engine first gives up everything except using memory, the files it already has
open, and taking calls. Opening files, calling out, starting programs and
signalling other processes are gone, and trying any of them ends the engine.

The supervisor must still start engines, so its cage is wider. It gives up
signalling and inspecting processes, removing and renaming files, closing the port,
and the network, except for calls that come in.

## Cannot be hit

| Trusted part | Why it matters |
|---|---|
| The outside: about 550 lines that hold the port, start the next supervisor, check the proofs and end old engines | If it dies, nobody starts anything |
| The operating system and the hardware | Out of reach for a normal program |

The outside does not know what a right answer is, and never sees the state. It only
knows which questions it asked.

Three more limits:

- **Three engines at the same moment is too many.** The server then starts again
  with an empty memory, and says so.
- **All engines run the same program.** A bug in it would hit all three alike, and
  they would agree on the wrong answer. This protects against damage, not bugs.
- **Proofs stop accidents, not attackers.** They are fingerprints, not secret
  signatures. Random damage has no real chance of making one that fits. Somebody
  who can choose which bits to flip could.

So the honest claim today is: **any one of the four processes running this server,
its machine code included, can be destroyed at any moment, and every bit of its
arena can be hit; it repairs both. Only a small watchdog and the operating system are
trusted.**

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
  shortens the life of a protected arena about sixteen times. Only one process can
  be wrecked per second.
- **Both servers get the same treatment.** One shot covers the same area on each,
  so the protected one, which is 7.5 times bigger, takes 7.5 hits on average. A
  wreck ruins one engine of each server; the unprotected one has only one. It has no
  supervisor to wreck.
