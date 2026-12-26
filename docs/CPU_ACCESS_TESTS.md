# Bounded CPU mapping-access matrix

This F2.3 slice exercises actual x86 accesses using the production mapper,
CPU feature admission, normalized exception entry and process cleanup.
`cargo xtask test-protections` runs 184 isolated faults: 45 common cases in
four QEMU `qemu64-v1` variants (SMEP/SMAP both off, SMEP only, SMAP only, both
on), plus SMEP execution and SMAP reads in each applicable enabled variant.
Four successful shared-mapping lifecycle runs additionally exercise actual imported
CPU reads, authority denial, allocation cutoffs, quota/exhaustion, revocation,
remap and exact reclamation using the production memory probe.
Each of the 48 fixtures builds once; `--feature-profile all` boots
that immutable image in a fresh VM for each applicable profile. Separate child
manifests and serial/QMP/command logs retain each result, including failures;
build/fixture/image identity is shared explicitly, with no retained VM state.
NX and supervisor WP remain required in every variant. Disabled optional
features do not count as a passed denial. The existing missing-feature admission
suite remains separate; this matrix does not boot without NX.

The original common cases are user data/stack/heap NX, user text writes, user stack-guard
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
QMP accelerator/status observations and commands are generated under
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

## October 19 evidence (historical)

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

At the October 19 checkpoint, F2.3 was partial: that campaign did not cover every kernel section/guard, temporary loader,
huge-page topology, firmware/MMIO/device mapping or physical CPU profile.
The existing stack-guard and missing-feature suites are not relabeled as this
four-profile matrix. General shared user aliases, runtime executable heap or
reprotection, PCID/global retention and SMP are outside the implemented mapping
contract. Re-run admission/guard suites when changing those contracts.

## Close-out criteria and evidence map

**Blocked:** qualification beyond the admitted single-BSP QEMU profiles requires
an exposed physical x86_64 machine and additional named firmware/device profiles.
Every locally implemented access criterion below has retained passing evidence;
the full command ended later at an unchanged pipeline deadline, whose separate
retry passes both modes within its original 90-second budgets;
the roadmap item remains unchecked pending that hardware qualification.

The [tracked index](evidence/f23-f14/index.json) maps each case to its original
source/image/fixture identity, raw serial, QMP transcript, command and artifact
hashes. `protections/kernel-<case>/<profile>/` and
`protections/user-<case>/<profile>/` contain base/SMEP/SMAP/both profile records.
Common build logs, patches and manifests sit in the parent case directory.

| Criterion | Retained local evidence | Status |
| --- | --- | --- |
| User data/stack/heap NX, text RO and unmapped guards | Six user fixtures in all four profiles; exact vector/CPL/error/CR2, normal peer completion and reclamation | Implemented, local evidence |
| Stale translations and cross-root identity | `heap-unmapped` in four profiles; [memory serial](evidence/f23-f14/memory/serial.log) retains remapped bytes, isolated roots, active-root denial and exact baseline restoration | Implemented, local evidence |
| W+X, foreign publication and sealed reprotection denial | `alias-rx`, `alias-ro`, `direct-nx`, `failed-protect`: warmed CPU bytes, unchanged allocations on denial, then exact CPU fault | Implemented, local evidence |
| Every kernel stack guard and usable stack NX | Fourteen `guard-*-lower/upper` writes and seven `stack-*-nx` fetches, each in four profiles | Implemented, local evidence |
| Linked text, rodata, initialized data, BSS and IDT permissions | `kernel-text`, `wp`, `rodata-write`, `rodata-nx`, `data-nx`, `bss-nx`, `idt-nx`; real data write/read before NX fetch | Implemented, local evidence |
| Retained handoff/initrd/loader and firmware mappings | `bootinfo-nx`, `initrd-nx`, `loader-nx`, `acpi-nx`, `reserved-nx` in four profiles | Implemented, local evidence |
| Device and inherited huge-page mappings | `apic-nx`, `huge-nx`: production APIC page and an observed 2-MiB inherited leaf in four profiles | Implemented, local evidence |
| Shared read-only imported leaves across profiles | Four `shared-access` runs use the unchanged production probe: CPU reads, active/foreign denial, all three OOM cutoffs, quota/saturation, revocation and full cleanup | Implemented, local evidence |
| Required NX admission excludes protection publication and application accesses | Four actual NX-disabled CPUs; [per-profile records](evidence/f23-f14/index.json), exact admission refusal and forbidden later proof checks | Implemented, local evidence |
| Full local verification gate | Clean `ffbcb4f4663a97fc19f81573493ef872614d7917` passes all 188 mapping cases and complete memory phase, then fails the unchanged validation pipeline deadline; separate pipeline retry passes both modes | Blocked: uninterrupted full-gate pass remains unavailable under observed host timing |
| Hardware/profile qualification beyond this reference | Physical x86_64 machine and named firmware/device profiles running the same exact-access checks | Blocked: dependency unavailable in this session |

Mapping-family fixtures inspect the sealed production tree without modifying its
permissions. Raw entries, table ancestry, slots, family bounds and actual leaf
size let the host reconstruct effective present/write/user/NX authority and
identity. Guards must be nonpresent; fetches must hit present supervisor NX
leaves; rodata/IDT must remain read-only. Missing, forged, duplicated, unordered,
wrong-family/range/permission/address/error records fail validation. Optional
features count as denial evidence only when their hardware readback enables them.

The loader leaves `BootInfo.framebuffer` empty and provides no framebuffer map
API; the local APIC is the admitted MMIO family. Descriptor names are those of
the validated boot ABI: `Reserved` does not identify every original UEFI runtime
attribute. The loader probe excludes the kernel image even though its allocation
also has boot-ABI kind `Bootloader`, and requires an observed supervisor NX leaf.
Its earlier four #GP results are retained as a rejected fixture regression under
`loader-selector-regression/`; the exact fault validator was not relaxed.

Temporary loader execution before kernel admission, new drivers/framebuffer
admission, absent 1-GiB or other firmware topologies, PCID/global retention and
SMP remain outside this implemented contract. They require separate admission
and access evidence; no broader hardware result is claimed.

## October 20 retained result

On clean `ffbcb4f4663a97fc19f81573493ef872614d7917`, `cargo xtask test` passes
**184 exact faults plus four shared-lifecycle cases** (46/47/47/48 total cases in
base/SMEP/SMAP/both), allocation rollback/exhaustion/reclamation, normal debug and
release boots, recovery, session recovery and scripting. It then fails the unchanged
validation-mode pipeline 90-second deadline at step 91/reply 0. A separate
`cargo xtask test-pipelines` retry passes both modes with the original budgets.
Power and console gates are run separately; their results are recorded in the index. The memory phase passes its
unchanged 60-second budget; its manifest and raw serial are tracked beside the
case artifacts. Four NX-disabled boots separately pass on clean `c8b13b8`; later
changes only format xtask output and correct the loader selector. NX admission
and production source are unchanged. All 307 Python tests, formatting, strict
xtask Clippy, documentation links and the lexical inventory check pass. The
inventory refresh changes only xtask source-context metadata; all 534 unsafe-site
identities are unchanged. No remote CI/integration result is claimed.

Three earlier full attempts timed out at unchanged 30-second network/input
budgets; one standalone memory command timed out later in process churn after
its scoped F2 proofs. Those original failed records remain retained. A
same-source/profile diagnostic reached `GENOS_READY` at 30.661 seconds without
fatal/failure markers; rebuilt disk/data hashes differed, so it is diagnostic
only. The final full attempt passes the original 30/60-second network/input/memory
budgets before its later pipeline timeout. The production sources and pipeline
harness are unchanged from the task baseline. Its failed pipeline guest is still
reporting consistent memory accounting, with no guest failure marker; the same
source/profile retry passes the unchanged 90-second gate. A
preliminary mapping run intentionally stopped to add IDT/shared-profile coverage
also retains its original failed base/aggregate statuses. No test or budget was
weakened, deleted or skipped to obtain a passing result. The full command remains failed; separate passing
subcommands do not relabel it as successful.

The [tracked index](evidence/f23-f14/index.json) and raw evidence survive removal
of regenerable `target/` and `build/`. Full-suite log SHA-256:
`08adcf5a8491a3c51beb5e3bcf6c0a71742e63575e31e9b70e05617475f03eec`.

## Bootstrap permission transactions (guest run pending)

Image protection, single-page tightening and final sealing each edit a private
clone before any root entry changes. This costs one additional hierarchy during
bootstrap. A rejected pass discards all splits and restores allocator accounting.
Generation IDs remain consumed. A successful pass retains the root address,
reloads CR3 and only then releases detached tables. This requires the existing
single-BSP, IRQ-masked bootstrap with PCID and global retention disabled.
Host tests inject failures across clone and split allocations and edited prefixes.
The memory image now requires an additional rejected second edit and compares
the hardware root and allocator snapshot before proceeding.
