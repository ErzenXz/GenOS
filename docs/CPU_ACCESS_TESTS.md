# Bounded CPU mapping-access matrix

This F2.3 slice exercises actual x86 accesses using the production mapper,
CPU feature admission, normalized exception entry and process cleanup.
`cargo xtask test-protections` runs 52 isolated faults: twelve common cases in
four QEMU `qemu64-v1` variants (SMEP/SMAP both off, SMEP only, SMAP only, both
on), plus SMEP execution and SMAP reads in each applicable enabled variant.
Each of the fourteen fault fixtures builds once; `--feature-profile all` boots
that immutable image in a fresh VM for each applicable profile. Separate child
manifests and serial/QMP/command logs retain each result, including failures;
build/fixture/image identity is shared explicitly, with no retained VM state.
NX and supervisor WP remain required in every variant. Disabled optional
features do not count as a passed denial. The existing missing-feature admission
suite remains separate; this matrix does not boot without NX.

The common cases are user data/stack/heap NX, user text writes, user stack-guard
writes, writes after heap unmap, supervisor IDT/text writes, RX/RO frame alias
writes, supervisor direct-map execution and a write after refused supervisor
protection changes. The heap fixture warms a writable translation, unmaps,
remaps the same address, requires zeroed bytes through a real CPU load, writes
and reads replacement bytes, unmaps again, then attempts the exact forbidden
store. The NX heap fixture leaves its allocation live at fault for production
fault cleanup to reclaim.

Alias fixtures warm the supervisor alias before publishing its user leaf.
They first require W+X and foreign-owner publication to fail without allocating
or changing sentinel bytes, then publish the allowed RX/RO/RW-NX mapping and
perform the forbidden CPU access. The sealed-protection fixture requires W+X
and writable reprotection requests to fail without allocation, then writes the
original protected text mapping. This covers the existing refusal contract;
it does not introduce a runtime reprotection API.

Each fault requires exact vector, CPL, error bits and CR2, exact feature
readback, and ordered unique proof. User faults must retain normal peer
completion and frame reclamation. Supervisor faults deliberately halt rather
than recover. Per-run manifests, source/fixture/image hashes, serial/QEMU logs,
QMP accelerator/status observations and commands remain under
`build/exception-evidence/`. Profile-specific serial copies and the aggregate
manifests are `build/serial-protection-*`. Host negative tests reject missing,
duplicated, forged, reordered and wrong-profile/address/error/cleanup proof;
the matrix command runs those tests before guest fixtures.

`cargo xtask test-memory` separately extends the real heap rollback probe:
32 injected allocation cutoffs and arena exhaustion remain mandatory. It warms
the heap translation, checks CPU bytes after denied active-root unmap, then
unmaps/remaps through the production backend. CPU loads at the same virtual
address distinguish zeroed replacement backing from a second root's sentinel
and verify the first root again. Both roots retain live heap leaves for full
teardown and exact allocator-baseline restoration. The exact heap proof includes
`cpu=remapped roots=isolated denied=intact`. This uses the bounded validation AC
read window documented in [translation retirement](TLB_RETIREMENT.md), with IRQs
masked and flags restored; production user copies retain their physical-alias
contract in [memory access](MEMORY_ACCESS.md).

## Evidence and open scope

On 2026-10-19, `cargo xtask test` passed on clean
`cefb42613227da8b337ba95edf2877923846ead1`. This includes the Rust host tests,
storage/network/SDK campaigns, memory allocation cutoffs and reclamation,
all 52 CPU faults, normal debug/release boot and recovery boot. The retained
full log is `build/f23-full-matrix.log`, SHA-256
`933209de5a299d42c63f1cced23ece6a583564881795f6f9b114de891592b254`.

The matrix retained 12 base, 13 SMEP-only, 13 SMAP-only and 14 both-enabled
passing manifests. An independent artifact check required 52 distinct
(mode, fault, profile) identities, the same clean source commit, exact serial
hashes and one shared fixture/image identity per each of fourteen faults.
`build/f23-matrix-summary.json` records the count and hashes; the aggregate
`build/serial-protection-manifests.log` SHA-256 is
`6244bd0f8201748143ff8b7812593a7dded19d03aa9c4d6bd4240e929edfcc30`.
Individual logs, commands, patches and manifests remain under the per-run
`build/exception-evidence/` directories. Earlier failed trials remain retained.

Targeted checks also passed: seven heap host tests, eleven evidence-contract
tests, sixteen exception harness tests, eight CPU-feature harness tests,
strict Clippy for the validation/memory kernel and xtask, formatting,
documentation links and the unchanged 53/100 roadmap count. The unsafe-inventory
check remains stale: nine source entries already differed at starting commit
`7ce0e7e`, with this item's new source context also requiring refresh. The
baseline diagnosis is `build/f23-preexisting-inventory.json`; integration must
refresh the generated inventory without treating it as a semantic safety proof.
No remote CI result is claimed.

F2.3 remains partial: this is not every kernel section/guard, temporary loader,
huge-page topology, firmware/MMIO/device mapping or physical CPU profile.
The existing stack-guard and missing-feature suites are not relabeled as this
four-profile matrix. General shared user aliases, runtime executable heap or
reprotection, PCID/global retention and SMP are outside the implemented mapping
contract. Re-run admission/guard suites when changing those contracts.
