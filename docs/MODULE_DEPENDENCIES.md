# Kernel presentation and authority direction

The serial-first kernel still compiles a dormant framebuffer path. Storage,
scheduling, process lifecycle, input transport and network code must not depend
on its renderer or recovery-shell command loop. The old path through
`display::FixedText` made VFS paths, task records and syscall requests appear to
depend on the display implementation even though they only need bounded text.

`kernel::console_text` now owns the copyable 160-byte text and line-kind values.
`kernel::geometry` owns plain coordinates and rectangles. Their interfaces have
no framebuffer, terminal or mutable authority. Display re-exports these types
for existing presentation callers; authority modules import the neutral modules
directly. This preserves the type layout and ABI while changing the dependency
direction. It does not enlarge VFS paths or the 80-byte user console syscall.

The display manager may read `&RamVfs` and `&TaskSnapshotSet` to make a view. It
does not receive mutable VFS, scheduler, process or storage authority. The
composition root and recovery shell may coordinate a user action with the
runtime; the renderer itself cannot mutate the authoritative state. Serial
diagnostic output from an authority module is a separate observability path and
must never become the operation's success condition.

`python3 tools/check_kernel_dependencies.py` checks every non-presentation Rust
source below `kernel/src/` for a direct `display`/`shell` dependency, except the
two composition roots and the recovery shell. It also rejects imports of
runtime/storage/process/network authority and mutable authority borrows inside
`kernel/src/display/`. Negative host tests prove these imports and borrows fail
the check; `.github/workflows/ci.yml` runs it in static analysis. The check is a
conservative source rule, while Rust's borrow checker enforces the immutable
view parameters. It is not a complete caller-invariant or unsafe-code audit;
those remain F4.2/F4.4.

## CPU context and bounded scheduling

`kernel::cpu_context` owns the native twenty-word saved frame, assembly offsets,
fresh register initialization and pure return checks. `userspace` supplies the
executable and stack bounds from its owned process and separately checks the
active CR3 for captured frames. A frame value or a successful bounds check does
not grant address-space authority. The selectors, flag mask, stack endpoints and
assembly frame layout are unchanged. Host tests check all twenty offsets, fresh
registers, every 16-bit selector, each flag bit and guard/range boundaries.
The fault harness still corrupts only deliberate initial return words in this
module; its validator remains production code.

`kernel::scheduler` owns a bounded round-robin cursor and immutable scan snapshot.
Each scan visits every slot once, starting after the last selected slot. Idle or
skipped scans do not advance it; invalid selections preserve it. Process dispatch
and the separate two-wakeup socket budget use independent instances. A batch
keeps its initial scan order even while the coordinator handles completions.
Readiness, process ownership, timers, dispatch, cancellation and cleanup remain
with `ProcessManager`. Host tests cover every ready subset of the current four
slots, equal bounded service, wake batches, empty/singleton capacities and cursor
overflow boundaries. This is policy evidence, not whole-system fairness or an
IRQ latency qualification.

These are scoped F4.1 extractions. Process construction, ELF mapping, lifecycle and
syscall coordination still need their own decomposition and ownership review. The current-process
binding now has a [scoped slot and explicit adapter contract](CPU_LOCAL.md);
the wider shared-state audit remains open.

## Native image admission

`kernel::native_image` owns the fixed image/stack addresses and a bounded,
immutable load plan. It borrows validated source slices and has no allocator,
paging, process-owner or publication interface. Its private page fields prevent
callers from constructing an unvalidated plan. Admission validates the whole
image before `userspace::build_process` creates an address-space root. The paging
adapter copies each bounded slice to an exclusively owned zeroed frame, maps the
validated permissions, and destroys the partial inactive root on failure. Stack
construction and process publication still belong to the coordinator.

The native layout and acceptance policy are preserved, including the required
sixteen initial data bytes and entry within executable memory rather than only
file-backed bytes. Eight host tests cover complete admission, every truncation,
late invalid segments, overlap/alignment/overflow, entry/data authority, the eight
executable-page budget and exact partial/BSS slices. Parser stress calls this
production seam; allocation injection distinguishes malformed-layout rejection
from valid-image OOM with budget zero. These checks do not qualify general ELF
applications or complete F4.1/F6.2.

`kernel::boot_image` separately owns immutable boot-lifetime image publication.
Its safe publish-once API preserves slice provenance and rejects replacement;
INIT and shell registration both validate admission before publishing. Each
launch still builds its own validated plan and inactive root. No paging, scheduler,
mutable process or executable authority is granted by the publication interface.
See [the ownership contract](CPU_LOCAL.md#immutable-boot-images).


## Typed process handles

`kernel::process_handle` owns the fixed process-capability metadata table, exact
handle encoding and boot-lifetime generation allocator. `ManagedProcess` owns one
`ProcessHandles` table and the shared `HandleTable`; the composition root retains
one `GenerationSequence` shared by every owner. A `ProcessKey` is a slot and
incarnation value, not proof that the target is live. Status, kill and reap still
check that exact key against the coordinator's current slot before acting.

Allocation finds metadata capacity first, reserves a generation, registers
Process/use authority, then publishes metadata. Full metadata consumes no
generation. Registry rejection spends the reserved generation but changes neither
table. The existing 48-bit exhaustion boundary is preserved: `MAX - 1` is the
last issued generation and `MAX` refuses further allocation without wrapping.
Close removes metadata only after registry revocation succeeds. Owner teardown
clears the shared registry before clearing subsystem metadata. Failed child
publication still reclaims the built child in `complete_process_launch`; a failed
reap copy-out still retains both child and handle in the coordinator.

Six host tests exercise production allocation/lookup/close code, every one-bit
handle mutation, owner separation, slot reuse, metadata and registry exhaustion,
registration collision, wrong-kind/rights denial, failed revocation, owner cleanup
and sticky generation exhaustion. The existing VM rollback and 257-launch
process-generation probes exercise the lifecycle adapter. The dependency checker
also rejects process-handle dependencies on lifecycle, paging, scheduling,
syscalls and I/O coordinators, including grouped/aliased references, and forbids
presentation from acquiring this module's authority. This is a conservative
source rule, not an unsafe-code or complete call-graph audit.

This F4.1 slice changes no ABI, capacity, error code or cleanup ordering. Revert
the module and its coordinator adapter together to roll back; no data migration
is needed. Process construction, lifecycle coordination, syscall coordination
and copy adapters remain open. Typed file ownership is now extracted as described
in the [criterion map](F4_CLOSE_OUT.md#typed-file-owner-contract).


Local evidence on clean implementation commit
`7e05b57925b1b382e2285bb750a0d8de0c45e15e` (October 19, Rust 1.97.0,
QEMU 11.1.2, matching `genos-q35-tcg-v4`): `cargo xtask test` passed end to end,
including 393 kernel host tests and all 19 VM workflows. The VM serial log
contains the full-table, failed-launch, reap copy-out and cancellation rollback
records plus the 257-launch stale-process-handle rejection. Storage/input/network,
standalone SDK, allocation rollback, all six protection faults, normal debug and
release boots and recovery acceptance passed. The retained full output is
`build/f4.1-evidence/full-test.log`, SHA-256
`441177f81811cc0655f6db8bb75e0f6dd4a0496691dc14bc88cca8ceb3442ca1`;
`build/f4.1-evidence/evidence-index.txt` lists all passed manifests.

The six targeted process-handle tests, five dependency-check tests, production
dependency scan, strict kernel library/normal/validation-binary Clippy, formatting,
Markdown links and whitespace checks also passed. Scoped unsafe inventory records
were refreshed for the three changed Rust files; their 24 unsafe constructs have
identical kinds and hashes to the starting commit. The repository-wide unsafe
inventory check still reports inherited IPv6/network/shell source drift, reproduced
against starting commit `a839037` in
`build/f4.1-evidence/unsafe-base-drift.log` and retained after this extraction in
`unsafe-inherited-drift.log` in the same directory. No unrelated inventory records
were accepted. This evidence update changes documentation only; F4.1 stays partial.


Merge validation with the roadmap branch (October 19): normal `cargo xtask build`
and validation `cargo xtask test-serial` passed, including the full-table,
failed-launch, reap copy-out and cancellation rollback records and the 257-launch
stale-process-handle rejection. All 404 kernel host tests, 59 xtask tests, five
dependency-check tests, eleven inventory-tool tests, the production dependency
scan, strict kernel-library Clippy and formatting passed. Local output is retained
in `build/merge-f4.1-*.log`. This targeted merge validation does not replace the
historical full-suite evidence above. The merged inventory refresh is limited to
`lib.rs`, `process_handle.rs` and `userspace.rs`; their unsafe construct kinds and
hashes are unchanged, and all other baseline entries are preserved from the
roadmap branch. At that October 19 validation, the repository-wide inventory
check still reported the inherited IPv6/network/shell drift; F4.1 remains partial.


## Typed file handles

`kernel::file_handle` owns metadata, snapshot attachment/revocation and bounded
per-owner generation allocation. The coordinator keeps the shared authority
registry and asynchronous request/lifecycle checks. Immutable metadata access and
explicit cursor operations replace mutable capability borrows. The
[criterion, failure and evidence map](F4_CLOSE_OUT.md) records the exhaustion fix,
negative/cleanup tests, compatibility and the remaining F4.1/F4.2 work.


## Remaining process adapter extraction

The October 21 continuation moves owned process/pending records to
`userspace_state`, private ELF mapping/rollback to `userspace_image`, launch and
terminal coordination to `userspace_lifecycle`, syscall action adaptation to
`userspace_syscall`, and assembly backing to `userspace_entry`. Host-testable
`userspace_copy` owns the copy adapters behind one process-bound Memory interface.
The dependency guard rejects construction imports of coordinator/registry
objects and copy-adapter imports of concrete process/mapping authority. This is
still a conservative lexical rule, not a complete call-graph analysis. The
[criterion map](F4_CLOSE_OUT.md#remaining-process-adapter-boundaries) records
failure, cleanup, rollback, tests and execution status for these seams. Earlier
partial notes above describe their dated sources.
