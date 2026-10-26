# ADR-0018: Enforce passive TCP owner budgets in transport admission

- **Status:** Implemented, local host evidence; broader fairness remains partial.
- **Date:** 2026-10-19
- **Related roadmap:** N1.3, N1.4

## Context and decision

The coordinator previously counted exact process owners across its handshake and
stream tracking arrays. Transport tests could exercise global capacity but could
not exercise that production per-owner check. Duplicate SYNs also caused an
immediate SYN-ACK and moved the handshake deadline without consuming a retry,
allowing indefinite reservation and repeated transmit work.

Store `SocketOwner` in each transport handshake and stream slot. Both admission
functions count both arrays against the existing two-slot owner ceiling. The
coordinator passes the slot/incarnation of the validated listener; a peer cannot
choose this identity. The existing single coordinator call transfers a completed
handshake into a stream after removing the handshake slot. Failed stream admission
uses the existing cancellation/refusal path. No second owner ledger is maintained.

Duplicate SYNs share the scheduled SYN-ACK retransmission timer. They neither
transmit immediately nor change the timer. The existing three-attempt policy
bounds transmissions and releases an unanswered reservation at 75 scheduler ticks
with regular polling. This does not rate-limit all inbound parsing or refusal
resets, and establishes no general TCP interoperability claim.

## Alternatives and consequences

A separate owner ledger would duplicate lifecycle state and need rollback at every
transition. A shared counting helper alone would test policy but leave the actual
transport unable to enforce it. Transport-owned counts follow slot cleanup directly
and allow wire tests to exercise real admission. Each fixed slot gains owner
metadata; packet/application buffer capacities and global slot counts stay fixed.

The coordinator remains responsible for capability validation, process cleanup
and application transfers. Host scripts combining the production transport and
socket queues do not prove live multi-process scheduling. The [close-out qualification](../TCP_OWNER_FAIRNESS.md) adds simultaneous
active/passive dispatch and shared per-owner state-machine/admission work limits.
The receive path still has global classification work; it cannot guarantee
upstream delivery under a saturated link. Idle expiry can refresh when useful
traffic progresses.

## Verification, migration and rollback

The [TCP requirement matrix](../TCP_REQUIREMENTS.md#cross-owner-budget-scripts-n13n14)
records deterministic seeds, negative controls, captures and replay commands.
Tests cover mixed handshake/stream owner exhaustion, incarnation distinction,
establishment transfer, failed transmit rollback, duplicate SYN lifetime, slow
readers, retry exhaustion, peer reset, cleanup and reuse. Run the clean-commit
`cargo xtask test` gate as well as the targeted host suite.

No ABI or persistent format migration. Reverting restores coordinator admission
and duplicate-SYN timer extension; keep the regression input and document that
failure if rolling back.
