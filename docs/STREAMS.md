# Bounded byte streams (C1 partial)

`kernel/src/stream.rs` implements an allocation-free unidirectional byte-stream
pool over `HandleTable`. It is a kernel library component, not yet reachable
through ABI 19 or instantiated in the process manager. C1 remains unchecked.
Structured endpoint messages and handle transfer are separate contracts.

Each `StreamPool<P, B>` reserves at most P streams of B bytes, one reader and
one writer per stream, and one readiness wait per end. Zero budgets reject
construction. The caller serializes every operation, supplies the exact owning
registry, and uses immutable process incarnation keys rather than recyclable
PIDs. There are no unsafe blocks, user pointers, hardware operations or scheduler
calls. The pool must persist across process reuse; reconstructing a pool resets
its identifier namespace and requires retiring all old handles and wait tokens.

Creation installs `StreamRead` and `StreamWrite` authority with use right 1 in
two distinct process registries with distinct incarnation keys. Equal owner keys
are rejected before registration. If either registry or the pool is full, no
stream or partial handle authority remains. Handle identifiers use reserved tag
`0xea`, monotonically advance across reuse, and reject exhaustion before wrap.
Failed admission can consume identifiers but never live capacity. Wait request
identifiers also reject overflow. The API creates ends directly in two registries.
`move_ends` also supports an
atomic exclusive batch move to another incarnation/registry. It preflights every
handle, direction, use right, owner, pending wait, duplicate and destination slot
before mutation. A rejected move preserves all registries and queued bytes;
success preserves bytes and peer authority and revokes the donor. Active waits
must be completed or canceled first. No identifiers are allocated by a move.
There is no duplication, endpoint aliasing or creation of both ends in one registry.

Reads and writes validate owner, exact handle, type and rights before I/O.
Nonempty operations return the available byte count, potentially smaller than
the buffer. Empty reads/writes return zero after authority validation. An empty
live stream read or a full live stream write returns `WouldBlock` without
changing bytes. Reads consume only the returned prefix and leave the rest of
the output untouched. Writes publish only the returned prefix. Closing the
writer preserves queued bytes; the reader drains them before reads return zero
and readiness becomes `Eof`. Closing the reader discards and clears its buffer;
nonempty peer writes then return `BrokenPeer`, even if the buffer was full.

Readiness is level based: bytes or free space mean `Ready`; EOF and broken peer
are terminal readiness states. `wait` registers a private exact handle/owner/
request token and refuses to replace an outstanding registration. `poll` rechecks
current state, returns `Pending` without retiring the registration, and retires
it on readiness. Canceling a matching wait returns true and retires it without
I/O; the caller must complete that exact request as canceled. Replayed tokens
cannot consume or cancel a newer wait. Closing local authority drops its wait;
polling its token returns `Closed`, including after slot reuse. `Closed` is a repeatable terminal observation,
not an instruction to complete a request again. The caller must supply the
correct registry and independently ensure one-shot scheduler completion. Tokens store no
user address and cannot trigger stale user copies.

`close_owner` is the explicit exit/fault/kill hook, to be called before clearing
the owner's unified registry. It closes both kinds of authority using the same
path as handle close. The caller must maintain registry consistency; violating
that invariant is a programming error. A peer retains authority and can observe
EOF or broken peer through its own wait. The stream slot is freed after both
ends close; an open peer deliberately retains the slot. Closed or consumed bytes
are cleared, and a reused slot starts empty.

`cargo test --offline -p kernel --lib stream::tests` runs ten retained tests:
partial I/O and ring wrap; exact waits, cancellation and readiness recheck;
writer death with buffered drain and blocked-reader EOF; reader death with
blocked-writer broken-peer result; local close while waiting and stale reuse;
wrong registry/owner/type/rights/direction; stream/registry/zero-budget/identifier
exhaustion and rollback; and 64 cycles of 100-byte transfers through a four-byte
buffer with partial-write retry, a slow reader and exact cleanup. Two additional
tests cover exclusive moves, batch exhaustion/collision/late rejection, retained
bytes, donor revocation and old wait-token denial.

Remaining C1 stream criteria: versioned syscall/runtime exposure, a persistent
process-manager-owned pool and admitted budgets, running creation/grant policy,
user-copy
failure atomicity, scheduler parking/wake and cancellation completion, lifecycle
hook wiring, and real Ring 3/QEMU exhaustion/peer-death/close-while-blocked proofs.
Host readiness polling here does not establish scheduler liveness or pipeline
behavior. No stable ABI, concurrency or performance claim is made. Reverting
this component and its two internal handle kinds changes no on-disk format or
public ABI; no migration is required.

The [C3 cooperative executor](PIPELINES.md) now consumes this exact stream pool
for bounded multi-stage and redirection-adapter host proofs. It does not add a
stream syscall or wire the active shell.

The [native spawn coordinator](NATIVE_SPAWN.md) uses these exclusive moves for
explicit stdio grants and unpublished-construction rollback. It remains a kernel component tested on the host with no active process-manager or syscall wiring.
