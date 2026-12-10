# Architecture decision records

Architecture decision records capture durable GenOS contracts and the reasoning behind them. They complement code, tests, subsystem documentation, the roadmap, and the limitations register.

Use an ADR for decisions that affect more than one implementation detail or are costly to reverse, including:

- boot and firmware contracts;
- exception-frame and privilege-transition layout;
- physical or virtual memory policy;
- scheduler, preemption, synchronization, and SMP design;
- process identity, capabilities, syscalls, and application ABI;
- filesystem or storage format;
- network socket and queue semantics;
- hardware-driver and DMA boundaries;
- package, update, trust, compatibility, or release policy;
- graphics and application isolation.

## Workflow

1. Open an architecture proposal issue.
2. Define the problem, current evidence, smallest useful slice, alternatives, failure paths, and acceptance criteria.
3. Discuss the contract before committing to a large implementation.
4. Copy [`0000-template.md`](0000-template.md) to the next four-digit number and a short lowercase title, for example `0001-x86-exception-frames.md`.
5. Set the ADR status to `Proposed` in the pull request.
6. Change the status to `Accepted` when the decision is merged.
7. If a later decision replaces it, keep the original file and mark it `Superseded by ADR-NNNN`.

Do not silently rewrite an accepted ADR to make history appear cleaner. Small corrections are acceptable when they do not change the decision. A material change should use a new ADR.

## Status values

- **Proposed:** under review and not yet the project contract.
- **Accepted:** the current project contract.
- **Rejected:** considered and deliberately not adopted.
- **Superseded:** replaced by a newer ADR.
- **Deprecated:** still present for compatibility but no longer preferred.

## Index

| ADR | Title | Status |
| --- | --- | --- |
| 0000 | Template | Template |
| 0001 | [Evidence-gated release and CI](0001-evidence-gated-release-and-ci.md) | Accepted in PR #4 |
| 0002 | [Normalized exception entry](0002-normalized-exception-entry.md) | Accepted in PR #6 |
| 0003 | [Explicit CPU page protections](0003-explicit-cpu-page-protections.md) | Accepted in PR #7 |
| 0004 | [Bitmap ownership and rollback](0004-bitmap-frame-ownership-and-rollback.md) | Accepted in PR #7 |
| 0005 | [Kernel-owned boot stack](0005-owned-kernel-boot-stack.md) | Proposed |
| 0006 | [Scrubbed frame release](0006-scrubbed-frame-release.md) | Proposed |
| 0007 | [Physical alias and copy authority](0007-physical-alias-and-copy-authority.md) | Proposed |
| 0008 | [Bounded littlefs growth](0008-bounded-littlefs-growth.md) | Proposed |
| 0009 | [Capability-explicit native ABI](0009-capability-explicit-native-abi.md) | Proposed |
| 0010 | [Single-BSP scheduling and interrupt work](0010-single-bsp-scheduling-and-interrupt-work.md) | Proposed |
| 0011 | [Device and coordinator boundaries](0011-device-and-coordinator-boundaries.md) | Proposed |
| 0012 | [Bounded GFS2 snapshot commit](0012-bounded-gfs2-snapshot-commit.md) | Proposed |
| 0013 | [Bounded user CPU context](0013-bounded-user-cpu-context.md) | Proposed |
| 0014 | [Terminal entry ownership](0014-terminal-entry-ownership.md) | Proposed |
| 0015 | [Monotonic logical clock](0015-monotonic-logical-clock.md) | Proposed |
| 0021 | [Ordered guest power requests](0021-ordered-guest-power.md) | Accepted for the experimental reference VM |

| 0016 | [Bounded kernel-buffer use grants](0016-bounded-buffer-use-grants.md) | Accepted for the bounded kernel-buffer interface |
| 0017 | [CPU-seeded entropy](0017-cpu-seeded-entropy.md) | Proposed |
| 0018 | [Bounded file tools](0018-bounded-file-tools.md) | Implemented; local evidence in FILE_TOOLS.md |

| 0020 | [Bounded console network diagnostics](0020-bounded-console-network-diagnostics.md) | Implemented; local evidence in FILE_TOOLS.md |

Add accepted ADRs to this index in the same pull request.

| 0023 | [Read-only user sharing](0023-read-only-user-sharing.md) | Accepted for the single-BSP kernel mapping API |

| 0024 | [Offline namespace manifests](0024-offline-namespace-manifests.md) | Proposed; implemented host slice for S2.3 |
| 0025 | [Process-owned serial console modes](0025-console-mode-ownership.md) | Proposed; implemented native slice for C3 |

| 0026 | [Bounded selectable child admission](0026-console-process-quota.md) | Proposed; C5 workflow and concurrency |
| 0027 | [Offline trusted-update store](0027-offline-trusted-update-store.md) | Proposed; partial SEC4/SEC5 host implementation |
| 0028 | [Offline littlefs import candidates](0028-offline-littlefs-import-candidates.md) | Proposed; bounded S2.3 host importer |
