# F4.4 unsafe-boundary review

**Implemented, local evidence:** all criteria below have retained source and
execution evidence; full regression passed on clean `15418aa`. This is an agent-assisted source review for
the admitted single-BSP x86_64 reference profile. It is not an independent human
review, hardware certification or proof that unsafe code has no defects.

## Criteria and retained evidence

| Criterion | Implementation and local evidence |
| --- | --- |
| [x] Every current site has a semantic record | [Manifest](unsafe-review/manifest.json) pins all 236 current Rust/assembly files, including safe caller context, plus C/header/linker sources. All 626 current lexical sites have path, line, column, category and construct digest, with individually recorded obligations, aliasing/lifetime, synchronization, assembly and failure containment. [Architecture: 159](unsafe-review/architecture.json), [memory: 148](unsafe-review/memory.json), [clients: 186](unsafe-review/clients.json), [drivers/runtime: 133](unsafe-review/drivers-runtime.json). |
| [x] Caller obligations and reference lifetime | Bootloader allocation/free, initrd admission, process publication, user-copy, page tables, FFI callbacks and fixture accesses are recorded with their actual callers. RamFs now consumes a borrowed slice; raw conversion lives only at validated boot handoff. Firmware page release is explicitly unsafe. |
| [x] Aliasing and synchronization | Records distinguish raw CPU/device backing from ordinary exclusive Rust borrows, active MMU roots from inactive construction, interrupt publication from completion authority, and permanent retention from reset-authorized page release. Existing [root/caller review](F4_CALLER_REVIEW.md) supplies the ownership map. |
| [x] Assembly clobbers, stack and return behavior | All six assembly files, inline/global/naked assembly, privileged helpers and entry callback declarations have records, covering register/flag constraints, interrupt/iret frames, ABI alignment, xstate/segment handoff and return-pointer retirement. The intentional Ring 3 guard store now uses assembly instead of a Rust invalid-pointer volatile write. |
| [x] Unsafe Send/Sync and implementer contracts | ScopedCell requires T: Send and nonescaping callbacks; PermanentDma requires T: Send, irreversible claim and non-Sync token. ContextSlot/BSP ownership, TableMemory, both PageAllocator implementations and all BufferMemory implementations are recorded. Both allocation traits require unsafe implementation because safe ownership wrappers rely on backend allocation/retirement guarantees. |
| [x] Negative, exhaustion and cleanup regressions | New initrd truncation/count/length/UTF-8/exhaustion/lifetime tests, firmware-free and unsafe-adapter compile-fail tests, invalid table depth/cycle tests and real FFI callback null/length/geometry rejection/reuse tests accompany existing rollback, pin exhaustion, reset retention, borrow escape and stale-authority tests. Source/test paths accompany each entry; execution results are recorded below. |
| [x] Missing/stale records fail closed | [Checker](../tools/check_unsafe_review.py) compares current identities/digests and full source/caller context, requiring all five review dimensions plus existing evidence. [Nine tests](../tools/test_unsafe_review.py) cover omissions, duplicates, changed constructs/callers/C/header/linker context, schema, nonlocal/symlink/missing evidence, repeated denial without mutation and valid retry. cargo xtask test runs checker tests and current coverage first. |
| [x] Required committed full regression | [Result](evidence/f4-unsafe/full.json) and [complete output](evidence/f4-unsafe/full.txt): cargo xtask test passed on clean 15418aa11ce78877a2c5d4d74318af074656d1cb in 2478.09 seconds, including 628 kernel tests, 103 xtask tests, all 188 protection cases and the final console workflow. No test, profile or deadline was weakened or skipped. |

Records are human-readable JSON, not inferred safety comments. Repeated text is
used where several lexical constructs implement one reviewed boundary; site
identity still distinguishes declarations, calls, nested assembly and test-only
accesses. References include executable tests and contracts; a contract file
alone does not establish execution. Command evidence identifies what ran.
Inventory counts are coverage denominators, not safety scores.
The large record delta is the complete site audit; Rust behavior/API changes
remain limited to four boundary fixes. Records land together so the checker
cannot accept a partially populated review.

## Defects and contract corrections

- Safe `RamFs::from_initrd(base, size)` constructed arbitrary-lifetime slices
  from integers. It now accepts a borrowed slice. The sole raw conversion follows
  validate_boot_info in kernel boot, handles empty input without a null slice,
  and states retained-memory, mapping and immutability assumptions.
- Safe `PageAllocator::free` exposed unchecked firmware address/count release.
  It now requires unsafe exact-allocation/phase/retirement obligations;
  noncloneable Pages Drop supplies them. PageAllocator itself now also requires
  unsafe implementation: safe Pages construction trusts a successful backend
  result to establish the live identity needed by Drop. A second compile-fail
  test rejects implementations that omit this explicit obligation.
- Safe `PinnedBuffer::allocate` performed unsafe failed-pin cleanup without
  implementer obligations. BufferMemory now requires unsafe implementation with
  fresh unpublished allocation and no-effect pin refusal. Production/model
  adapters document why they satisfy that contract.
- Init's fault token used write_volatile on an unmapped guard, violating Rust's
  valid-pointer requirement. Explicit mov assembly expresses the CPU fault with
  register inputs, normal memory effects, no stack use and unchanged flags.
  Exception fixture substitutions target that same instruction.
- userspace_entry::enter now distinguishes its live immutable context snapshot
  from stationary process-owned xstate/segments. Clone release explicitly requires
  matching depth and retired/unpublished root translations.

The original clean `15418aa` execution below reviewed 621 sites. The current
source-context manifest and checker cover 626 after subsequent source changes;
that historical full run is not an exact-current-source result.

## Scope and maintenance

Review covers all repository lexical sites, including dormant code, test cfgs,
macros and fixture data. The scanner does not expand dependency macros or audit
external Rust/firmware implementations. The C provider remains a pinned trusted
vendored dependency; review checks its Rust/C boundary, pointers, ABI and callbacks,
and the manifest pins C/header context. Trusted firmware, mapped PCI BARs and
coherent cooperative devices are explicit reference assumptions, not established
by pointer arithmetic or volatile access. SMP, hostile-device DMA isolation,
noncoherent hardware and recoverable arbitrary nested Rust entry retain separate
roadmap requirements. No unavailable KVM, physical machine, human reviewer or
multi-day run is required for this source-review criterion on the TCG profile.

For a source change, inspect the full changed boundary and callers, update its
records (including shifted positions), then explicitly refresh manifest source
hashes and lexical baseline. The checker has no command that labels new code
reviewed or fabricates semantic text. New C/header/linker files require review.
Python/configuration changes still need ordinary review; this manifest is not an
arbitrary repository integrity tool.

Rollback reverts affected API/callers and records together. No disk format,
syscall ABI or queue capacity changes. Reverting API/fault fixes restores their
documented defects. Local execution does not establish remote integration.

## Command evidence

The [targeted command manifest](evidence/f4-unsafe/targeted.json) and
[complete output](evidence/f4-unsafe/targeted.txt) retain all 17 successful commands,
bound to the source-context manifest digest. They include 373 Python harness
tests (nine checker regressions), 19 kernel compile-fail doctests, the two firmware
compile-fail tests, 22 bootloader unit tests, focused initrd/DMA/table/provider
tests, formatting, Markdown links and strict production-target Clippy. A broader
test-target Clippy diagnostic also exposed existing test-only drop_non_drop and
host-model large-enum lints in unchanged source; these are not represented as
passing production checks and no lint was suppressed.

Full qualification passed on clean `15418aa11ce78877a2c5d4d74318af074656d1cb`,
with clean working-tree checks before and after. The [hashed capsule index](evidence/f4-unsafe/index.json)
binds the command, source-context manifest, review records and retained text.
It includes [ten validation-phase manifests](evidence/f4-unsafe/validation-manifests.json),
[188 protection manifests](evidence/f4-unsafe/protection-manifests.txt),
[actual memory/cleanup serial](evidence/f4-unsafe/serial-memory/serial.log),
[guard-fault fixture and results](evidence/f4-unsafe/guard/manifest.json),
[terminal-reset TX reclamation](evidence/f4-unsafe/power/shutdown/manifest.json)
and the [final console workflow](evidence/f4-unsafe/console-workflow/manifest.json).
Normal debug/release/recovery manifests are retained alongside them. Rust 1.97.0,
QEMU 11.1.2, firmware/image/fixture hashes and genos-q35-tcg-v4 plus its four
protection variants are recorded in those manifests. Execution used ARM-hosted
TCG, not KVM. Runtime and compiler source did not change after this successful
run; the final commit retains evidence and updates review/status prose only.
Regenerable target/build output is not the retained review record.

The [first full invocation](evidence/f4-unsafe/interrupted-first-full.json) on
clean aadade0 was deliberately interrupted after host, validation, allocation and
initial protection phases to correct the PageAllocator backend contract. Its
[partial output](evidence/f4-unsafe/interrupted-first-full.txt) is retained as
interrupted, not passing qualification. The corrected 15418aa commit subsequently
passed the entire suite with unchanged tests and deadlines.

## Merge integration validation

Merge `2b92d0a` preserves F6.2's additional storage roundtrip assertion: apply
an encoded snapshot to a fresh namespace and compare it with the original.
Review of the complete harness found no new unsafe sites or changed caller
obligations; only that file's source identity is refreshed in the inventory and
review manifest. The retained capsule above still describes `15418aa`, including
its original manifest digest, rather than a full regression of this merge.

Local merge checks passed: validation-image build, 639 kernel tests with the
growth provider, 22 bootloader tests, 21 compile-fail doctests, 103 xtask tests,
16 parser-stress tests, 383 Python harness tests, formatting, Markdown links and
strict kernel/bootloader/init target Clippy. The refreshed inventory and all 621
review records pass their checkers. The complete VM regression was not rerun.


F7.2 merge `02da0b3` keeps the borrowed-slice initrd API and adds complete
archive admission before file publication. The safe parser retires malformed
iteration with checked bounds and preserves caller-owned immutable storage.
The boot raw slice and all 621 unsafe construct/context identities are unchanged;
review of the safe parser, combined xtask checks and historical baseline fixture
adds no unsafe obligations. Their full source identities are refreshed in the
inventory and semantic-review manifest. The added retained baseline fixture
accounts for the 224th scanned source file.

The [clean merge host record](evidence/f72-merge-2026-10-21/result.json) retains
634 kernel and 22 bootloader tests, including eight combined RamFs regressions.
Local targeted checks also passed normal and validation kernel builds, 19 kernel
compile-fail doctests, 103 xtask tests and the inventory/review/evidence checker
regressions. These checks supplement the historical full-suite capsule above;
the complete VM regression was not rerun for this merge.

## H-VM profile boundaries

The H-VM change adds per-site records in `unsafe-review/hvm-block.json`,
`hvm-console.json`, `hvm-network.json` and `hvm-admission.json`. The records review
static DMA lifetimes, split-ring ownership, terminal-reset-only restart, exact
completion checks, pre-publication BAR probing and retained supervisor identity
mappings. Unchanged constructs keep their existing records at refreshed locations;
seven network lifecycle records now state the bounded restart contract. The
manifest pins the changed caller context. Host fixtures use synchronous RAM;
the [modern VM matrix](VIRTIO_PROFILE.md) separately executes devices. TCG MMIO
behavior is assumed; no physical PAT/MTRR, hostile-device or noncoherent-platform
qualification is inferred. Close-out adds sticky startup-reset exhaustion across
later lifecycle calls and clears console queue/payload fields only after observed
reset; typed DMA writes make no padding-byte scrub guarantee. The updated 687-site
inventory/review checks and the [complete locked run on clean `a6693a3`](evidence/hvm/full-a6693a3/result.json)
pass, with [retained host and VM evidence](VIRTIO_PROFILE.md).
