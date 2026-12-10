# Merged roadmap batch audit

`cargo xtask test` passed in full on clean
`ea3ca5eae12da21cb8e94e65bcdf436a7adc5207`, after the CG/CH/CI merges.
The checkout was clean before and after execution. [Complete output](full-suite.txt)
includes 634 kernel tests, 103 xtask tests, all 188 CPU mapping-access cases,
normal boots, recovery, scripting, pipelines, console modes, power and the final
passing console workflow. No failure required a code fix or rerun. No test,
profile, deadline or assertion was weakened or skipped.
[Result and hashes](result.json) identify the tested source and retained output.
The follow-up commit changes only roadmap wording and this evidence record.

## Checkbox audit

The diff from `c5d821b05541cec548eb4e4e5727efd345f22ca0` newly checks exactly
F4.4 and F6.2. Both retain `[x]`; no criterion was found without local evidence.
This audit examines the source and actual retained passing tests, rather than
treating inventory counts or the existence of a test filename as completion.

- **F4.4:** [621 semantic records and criterion map](../../F4_UNSAFE_REVIEW.md)
  cover caller obligations, aliasing/lifetime, synchronization, assembly
  clobbers/frames and failure containment, including unsafe Send/Sync and backend
  implementer contracts. Records distinguish ordinary borrows, CPU/device aliases,
  retained allocations and reset-authorized release. The retained full and targeted
  logs actually run boundary rejection, failed-pin cleanup, allocation exhaustion,
  page-table cycle/depth/rollback, ScopedCell reentry/contention/unwind,
  PermanentDma retention/handoff and compile-fail lifetime/API obligations.
  All 84 capsule hashes match. The current-source [checker](unsafe-audit.txt)
  and [nine missing/stale/schema/path regressions](unsafe-tests.txt) pass.
  Current merged execution above supplements the historical qualification;
  neither lexical coverage nor execution proves all unsafe code correct.
- **F6.2:** [targets, production modules, invariants and replay commands](../../../tools/coverage-fuzz/README.md#f62-acceptance-checklist-and-evidence-map)
  cover boot maps, both ELF formats, paths, partitions/snapshots,
  Ethernet/ARP/IPv4/IPv6/ICMP/UDP/DHCP/DNS/TCP, descriptors and syscall/handle
  operation sequences. All 19 retained coverage-guided campaigns validate their
  committed source, runtime, logs, input counts, nonzero coverage, corpus growth
  and final inputs. All 71 close-out hashes match. The retained replay passed
  49 regression fixtures and 24,797 prefixes; fixed cases have named invariants
  and replay commands. The target/assertion implementations remain unchanged
  from campaign source. The fresh [campaign audit](fuzz-audit.txt) and
  [15 harness/audit tests](fuzz-tests.txt) pass. This remains bounded host parser
  and admission/registry sequence evidence, with the documented CPU/device
  exclusions; no new campaign or exhaustive-coverage claim is made.

F7.2 stays unchecked and Partial: exhaustive historical counterexample and
guarantee-boundary review remains missing. Independent review, hardware
qualification and sustained single-boot qualification remain separate gates.
Roadmap wording now distinguishes the separate F4.4 review from earlier F4.3/F4.5
slices and distinguishes completed F6.2 campaigns from unfinished long-run work.
