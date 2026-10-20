# October 20 merged-batch audit

Scope: `ce0ce33128fe4c8545478c3fba211f3e6bc7ecff` through merged
`edff39b06d80a970325dfd28c33fa619d9d53d1b` (BP, BQ and BR).

## Roadmap completion audit

The ordered checkbox state and criterion text are identical at both commits:
130 entries, 70 checked. The batch changes continuation paragraphs only. There
are **zero newly checked items**, so there are no completion claims to downgrade.
F1.4, F2.3, F6.6, N1.1 and N1.2 remain unchecked with their missing criteria.

All changed roadmap link destinations exist. The retained indexes were checked
against local files and SHA-256: F2.3/F1.4 has 1,559 matching files, F6.6 has 59,
and N1 has 32. This checks retention, not closure: F1.4 still retains two strict
TCG IRET failures, physical qualification is missing, the 24-hour pressure run
is unexecuted, and the TCP checklist still identifies implementation/test gaps.
Historical branch suite failures in the roadmap are historical evidence, not
a statement about the eventual merged-source full-suite result.

## Integration failure and fix

The full `cargo xtask test` on clean `edff39b` passed all host unit tests but
failed the network VM contract at 120 seconds. It did not issue a freshness
challenge because concurrent-stream and regression-budget proofs were missing.

The validation shell waited on writable readiness while draining queued send
bytes. Spare queue capacity made that wait immediately ready 384 times; the
400-iteration service loop then closed the live stream before its third loss
retransmission. The RFC 6298 timer change exposed this pre-existing busy wait.

Commit `6e0dfff` makes the drain phase wait for close/error with the existing
two-tick timeout before polling queued bytes again. The 400-iteration limit,
host deadlines, transport timers, fault injection and proof assertions remain
unchanged. `cargo xtask test-network` on clean `6e0dfff` passed both VM variants.
The network proof retains three retransmissions/congestion events, two completed
concurrent streams, exact payloads and the original regression budgets.

[Raw failure and targeted fix evidence](evidence/merge-2026-10-20/index.json)
retains full command output, manifests and serial logs with hashes. The complete
suite must also be run on the clean integration head; a targeted network pass
does not substitute for it.
