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

## Close-out criteria and evidence map

The admission scope is one BSP, four-level identity supervisor mappings, no PCID
or global retention, and four optional SMEP/SMAP combinations. An absent optional
feature cannot count as denial evidence. These criteria separate implemented
mapping families from additional hardware/profile qualification.

| Criterion | Executable evidence | Retained close-out evidence |
| --- | --- | --- |
| User data/stack/heap NX, text RO and unmapped guards | `test-protections`: six user fixtures in every profile; exact fault, peer completion and allocator cleanup | Pending current-source campaign |
| Stale translations and cross-root identity | `test-memory`: heap/shared mapping CPU reads, active-root denial, 32 heap allocation cutoffs, quota/arena exhaustion, revocation and exact baseline reclamation | Pending current-source full gate |
| W+X, foreign publication and sealed reprotection failure | Alias and failed-protection fixtures warm bytes before denial and require unchanged allocations before the real fault | Pending current-source full gate |
| Every kernel stack guard and usable stack NX | Fourteen `guard-*-lower/upper` stores and seven `stack-*-nx` fetches, in all four profiles | Pending current-source campaign |
| Linked text, rodata, initialized data and BSS permissions | Existing text write plus `rodata-write`, `rodata-nx`, `data-nx`, `bss-nx`; real volatile data round trip before NX | Pending current-source campaign |
| Retained loader handoff, initrd, loader, ACPI and reserved firmware mappings | `bootinfo-nx`, `initrd-nx`, `loader-nx`, `acpi-nx`, `reserved-nx` | Pending current-source campaign |
| Device and inherited huge-page mappings | `apic-nx` uses the production local APIC page; `huge-nx` discovers an existing supervisor NX huge leaf | Pending current-source campaign |
| Missing required NX excludes application accesses | `test_cpu_features.py --case missing-nx --feature-profile all`, four actual NX-disabled CPU variants | Pending current-source campaign |
| Hardware/profile qualification beyond this reference | Physical x86_64 machine and named firmware/device profiles with the same exact-access checks | Blocked: no physical x86_64 test machine exposed to this session |

New mapping fixtures observe the sealed production tree without modifying any
permissions or mappings. They retain family bounds, actual leaf size and effective
present/write/user/NX permissions, then announce the exact access address. Guards
must be nonpresent; instruction accesses must hit present supervisor NX leaves;
rodata writes must hit read-only leaves. The validator rejects missing, malformed,
duplicated, unordered, wrong-family, wrong-range or wrong-permission records.
Each profile starts a fresh VM using the same immutable per-fault image.

The current loader leaves `BootInfo.framebuffer` empty and exposes no framebuffer
mapping API; a fabricated framebuffer result is not included. The local APIC is
the admitted MMIO family. Firmware/loader descriptor names are those preserved by
the validated boot ABI: `Reserved` is not a claim to identify every original UEFI
runtime attribute. The huge-page test qualifies the leaf size actually observed,
not absent 1-GiB or arbitrary mixed firmware topologies. Temporary loader execution
before kernel admission is outside the sealed kernel access contract. New drivers,
framebuffer admission, other firmware topologies, PCID and SMP require new tests.
