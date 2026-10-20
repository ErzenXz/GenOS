# F3 read-only sharing continuation — retained local evidence

Implementation source: `78c7752017851f58902b741ea5641f2828b96dee`.
The [result manifest](result.json) identifies commands, source/archive/log hashes,
clean-tree checks, limits and remaining criteria. This evidence-only continuation
adds documentation and logs after the tested implementation commit.

- [Full suite](full-suite.txt): `cargo xtask test` passed in 1231.366 seconds;
  561 kernel host tests, reference VM memory/rollback, 52 CPU protection probes,
  storage, SDK, normal/recovery boots and console fixtures passed.
- [Memory environment/identity](memory-manifest.txt) and [serial proof](memory-serial.txt):
  exact ordered `FRAME_USER_SHARING_READY` plus ownership, buffer pins,
  translation retirement, all 32 heap and ten construction cutoffs/reclamation.
- [Pinned Miri](miri.txt): all 20 grant tests passed with strict provenance and seed 1.
- [Static/compile-fail checks](static-checks.txt): formatting, links, unsafe inventory,
  strict library/kernel Clippy, 16 compile-fail examples, metadata budgets and harness validators.
- [Current-consumer reference audit](current-consumer-audit.json): source hashes
  and reviewed production/validation reusable-page lifetime boundaries.

The [initial full run](initial-full-suite.txt) failed in the no-HTTP lane after an
unexpected successful TCP response. Its [manifest](initial-network-manifest.txt)
and [serial log](initial-network-serial.txt) are retained. The later full retry
passed without changing network code or budgets; the initial cause is unconfirmed.
Miri's [first cache attempt](initial-miri-cache-denial.txt) was denied outside the
sandbox; [explicit temporary sysroot setup](miri-setup.txt) used installed sources
offline before the final passing run.

F3.1/F3.2 remain partial. Dynamic-driver adoption, real device quiescence/device
translation retirement and IOMMU isolation still need implementation and evidence.
SMP retirement is a future profile obligation; AP admission is disabled. Sharing
is a kernel-only RO/NX API, without a userspace syscall, writable sharing or
re-export. The new VM sharing probe checks PTE/copy denial and CPU reads, rather
than imported-leaf Ring 3 write/execute faults. No remote or physical-hardware
qualification is claimed. See the [complete checklist](../../FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence).
