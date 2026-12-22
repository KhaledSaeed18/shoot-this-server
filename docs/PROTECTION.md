# What is protected, and what is trusted

A claim about surviving damage is only as good as its list of exceptions. This
is the list.

## Can be hit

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

## Cannot be hit yet

| Trusted part | Why it matters |
|---|---|
| The interpreter's machine code | A flip there could do anything |
| The interpreter's working values during one instruction | Hits land between instructions, never inside one |
| The addresses and lengths of the memory blocks, and the repair counter | A wrong address would lose the whole arena |
| The table used to compute check bits (1 KiB) | A flip would cause false repairs |
| The host that passes requests in and collects replies | It holds the reply after the program sends it |
| The operating system and the hardware | Out of reach for a normal program |

So the honest claim today is: **every byte of this program's memory can be hit,
and it repairs itself; the interpreter is trusted and cannot be hit.** It is not
"the server process survives random flips".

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
  shortens the protected server's life about sixteen times.
- **One shot covers the same area on both servers**, so the protected one, which
  is 2.5 times bigger, takes 2.5 hits on average.
