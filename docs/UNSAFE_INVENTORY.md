# Unsafe source inventory

The separate [F4.4 semantic review](F4_UNSAFE_REVIEW.md) records current per-site
obligations and source identity. `python3 tools/check_unsafe_review.py` checks
coverage/staleness; neither checker infers a semantic verdict. Its criterion
table owns current qualification; F4.2 migration notes below are historical.

`tools/check_unsafe.py` inventories lexical Rust `unsafe` blocks, functions, impls,
traits, extern blocks, attributes, otherwise unclassified unsafe keywords, and
`static mut` declarations (including extern declarations and macro bodies).
It also records `asm!`, `global_asm!`, `naked_asm!`, and standalone `.s`, `.S`, and
`.asm` files. It uses only Python's standard library.

```sh
python3 -m unittest discover -s tools -p 'test_unsafe_inventory.py'
python3 tools/check_unsafe.py --check
python3 tools/check_unsafe.py --diff
```

`--check` and `--diff` return 1 when the inventory differs or the baseline is
missing, and 2 for a malformed baseline, unreadable source, or scanner error.
Neither changes the baseline. `--json` prints the current inventory for other
review tools. The default source root is the repository containing the script;
`--root` and `--baseline` support isolated test fixtures.

## What the baseline preserves

The checked file is `docs/unsafe-inventory.json`. Every site includes its path,
category, line/column, end line, nearby source context, and a SHA-256 digest of
its lexical construct. Every Rust or assembly source file is also hashed in full,
including comments and sources with no unsafe sites. Consequently, removing an
unsafe site, deleting a safety comment, changing a distant caller, or preserving
the count while changing a block fails the check. The baseline also records the
scanner's scope, exclusion rules, context size, and category counts; a baseline
with omitted context or a smaller scope does not match.

After reviewing a source change and its inventory diff, explicitly regenerate:

```sh
python3 tools/check_unsafe.py --diff
python3 tools/check_unsafe.py --write-baseline
python3 tools/check_unsafe.py --check
```

Review the baseline change together with the source change. Do not regenerate it
as an automatic response to a failed CI check. Baseline regeneration is an explicit
acknowledgment of changed source context; it is **not** a safety certification.
Any source edit, including an ordinary comment or test change, can require an
update because full-file context is deliberately retained by its digest.

## Scope and limitations

The scanner skips nested comments and ordinary, byte, C, and raw strings. Character
literals, lifetimes, raw identifiers, and escaped delimiters have regression tests.
Unterminated strings/comments and unbalanced inventoried constructs fail closed.
All source `cfg` branches and Rust macro definitions are included. `static_mut`
sites cover the complete declaration through its terminating semicolon, including
nested initializer groups. Missing termination or unbalanced groups fail closed.
Lifetimes such as `&'static mut T` are not declarations. Rust macros are
not expanded, so macro-generated unsafe operations and assembly emitted by build
scripts cannot be inferred from this inventory. Assembly files are counted once
per file, rather than pretending that an instruction count measures safety.

Directory names `.git`, `.cache`, `target`, `build`, `dist`, `out`, `generated`,
`vendor`, `node_modules`, and `__pycache__` are excluded at every depth. These exact
rules are stored in the baseline. Generated output elsewhere is deliberately
included. The exact repository path `docs/evidence/f72-continuation/framebuffer`
is also excluded: it contains archived source copies and wrappers for historical
defect replays, rather than current workspace implementations. This path is
recorded in `excluded_repository_paths` in both inventory and review scope.
The exclusion applies to Rust/assembly and auxiliary C/header/linker scanning;
production framebuffer sources and neighboring evidence directories remain
included. Historical replay identity is checked by its retained capsule audit,
not by assigning current-source semantic review records to old implementations.
Source-file symlinks fail closed. Directory symlinks are not followed.
Source files must be valid UTF-8. No dependency source outside the repository is
included. If handwritten source is introduced into an excluded directory or
through a directory symlink, update the scanner scope as a reviewed code change.

This is a lexical inventory, not a Rust compiler frontend, ownership analysis,
call graph, or semantic proof. In unusual Rust type syntax, the construct digest
may cover a smaller lexical group than an entire declaration; the full-file digest
still detects every source change. The tool does not infer caller obligations or
protected invariants, and it does not mark any site as reviewed. The separate
[semantic records](F4_UNSAFE_REVIEW.md) examine complete source and callers,
rather than treating nearby context excerpts as the review.

## Mutable kernel globals (F4.2)

**Implemented, local evidence:** physical-memory coordinator state and IRQ-shared
PS/2 state now own their storage through `ScopedCell`; neither adapter publishes
a raw pointer or uses `static mut`. The reused cell's private `UnsafeCell` and
acquire/release flag establish exclusive Rust access; its higher-ranked callback
prevents safe mutable-borrow escape. Neither adapter introduces an unsafe block
or a new Send/Sync implementation. Both retain IRQ masking, execution-scope
admission, fatal refusal markers, initialization policy and owned return values.
See [memory](MEMORY_ACCESS.md), [input](INPUT_OWNERSHIP.md) and the
[cell contract](COORDINATOR_ACCESS.md).

The following source map assigns ownership roles to production kernel globals,
including interior-mutable objects and aliases into `cpu::BSP` and `cpu::BSP_ARCH`. It excludes test
statics and immutable linker symbols. Grouped names mean all declarations in the
named block; aliases are not additional objects. These are access roles; the
separate [caller review](F4_CALLER_REVIEW.md) records their reviewed invariants,
without extending hardware support.

| Object / source | Class and access boundary |
| --- | --- |
| `memory::STATE` | Coordinator-owned; owned cell, masked private callback; ordinary IRQ and emergency callers forbidden. |
| `input_hw::STATE` | IRQ-shared; owned cell, masked private callback for coordinator and PS/2 handlers. |
| `network::NETWORK`, `storage::STORAGE`, `runtime::VFS_ROLLBACK`, `entropy::ENTROPY` | Coordinator-owned; owned cells with non-waiting scoped access. |
| `userspace` counters/flags from `PROBE_PASSED` through `PROCESS_HANDLE_GENERATIONS`; `stored_program::NEXT_GENERATION` | Coordinator-owned; atomic counters, diagnostic counters and generation sequences, including ordinary process-entry accounting; no mutable-reference API. |
| `growth_provider::NEXT_FILE_ID` | Coordinator-owned feature-scoped authority sequence; checked atomic allocation, sticky exhaustion, no cleanup reset. |
| `smp::TABLES` | Boot-only isolated AP page-table publication; one permanent raw claim before IPIs, then hardware readers/A-D updates; retained on all terminal outcomes. |
| `smp::APS` | Composite boot-startup owner in terminal AP-parking experiment; AP-private permanent stack/table backing, emergency-safe fatal stacks and cross-CPU atomic phase/report/park handshakes. No BSP runtime sharing. |
| `virtio_vm_probe::{BLOCK,CONSOLE}` | Coordinator-owned isolated validation device backing; permanent claims, scoped local polled owners; reset/timeout/removal retain allocations. |
| `userspace::{PROGRAM_STORAGE,INIT_IMAGE,SHELL_IMAGE}` | Boot-only publication through `ImageSlot`, then immutable slices. |
| `cpu::BSP.current_process`, `.paging` (aliases `CURRENT_PROCESS`, `CPU_PAGING`) | Coordinator-owned; scoped process publication and paging phase/root admission. Raw process/assembly caller obligations remain. |
| `cpu::BSP.execution` (`arch::EXECUTION`) | IRQ-shared; atomic execution/IRQ scope admission, emergency callers forbidden. |
| `cpu::BSP.interrupts` (clock, tick/IRQ counters, validation masked-time counters; aliases in `interrupts`/`arch`) | IRQ-shared; masked scoped clock plus atomics; no mutable counter references. |
| `network_device::{VIRTIO_INTERRUPT_EPOCH,VIRTIO_INTERRUPT_PENDING}` | IRQ-shared; atomic readiness publication. |
| `network_device` telemetry from `VIRTIO_RX_INTERRUPT_COMPLETIONS` through `VIRTIO_QUEUE_NOTIFICATIONS` | Coordinator-owned; atomic observations/accounting; IRQ handler publishes only epoch/pending. |
| `network_device::VIRTIO_DMA` and its CPU-only TX allocation record | Coordinator-owned permanent queue/RX claim, with concurrent device DMA; the separately granted TX page has an exclusive device pin. Only observed terminal reset authorizes descriptor clearing, pin retirement and TX-page release; timeout retains it. |
| `arch::BOOT_CLAIM`, `BSP_ARCH.{stack_guards_ready,idt}` (`arch` aliases) | Boot-only phase/publication; IDT has an irreversible raw claim and isolated read-only payload page; CPU table readers persist. |
| `BSP_ARCH.gdt` (`arch::GDT`) | Boot-only Rust initialization through one irreversible `PermanentDma` claim and raw payload pointer; CPU descriptor accessed/busy-bit writes persist after token drop. See the [caller review](F4_CLOSE_OUT.md#gdt-tss-caller-review). |
| `BSP_ARCH.{boot_stack,interrupt_stack,privilege_stack}` (`arch` aliases) | Coordinator-owned active stack backing after boot setup; hardware/RSP access, not ordinary callback-owned Rust values. Permanent raw claims precede naked entry/initial clearing; geometry is payload-relative. [Caller review](F4_CALLER_REVIEW.md#architecture-and-assembly-boundary). |
| `BSP_ARCH.tss` (`arch::TSS`) | Emergency-safe role: permanent claimed raw backing, boot-only Rust initialization with packed-field writes; entry assembly later owns IST field writes. See the [caller review](F4_CLOSE_OUT.md#gdt-tss-caller-review). |
| `BSP_ARCH.{double_fault_stack,nmi_stack,machine_check_stack,debug_stack}` (`arch` aliases) | Emergency-safe role required; dedicated permanently claimed raw stacks shared with entry assembly; emergency paths are terminal. [Caller review](F4_CALLER_REVIEW.md#architecture-and-assembly-boundary). |
| `BSP_ARCH.entry.{config,parent,active}` (`entry_guard.S` layout offsets) | Boot-only raw config publication; emergency-safe assembly guard role for parent/active state. [Caller review](F4_CALLER_REVIEW.md#architecture-and-assembly-boundary) records its assembly-only active-last protocol. |
| `BSP_ARCH.user_return.{rsp,rip,xstate,segments}` (`userspace_entry` assembly offsets) | Coordinator-owned entry/return backing for one active BSP process; ContextSlot scopes one assembly owner; all four words retire before root/unpublication. [Caller review](F4_CALLER_REVIEW.md#architecture-and-assembly-boundary). |

The raw mutable Rust kernel declaration `cpu::BSP_ARCH` owns the complete
architecture companion. No whole-record Rust reference is formed: disjoint
claim wrappers supply raw table/stack payloads, while assembly accesses entry
and return fields using shared checked layout offsets. The boot publisher writes
raw packed-field addresses once; later assembly consumes config and owns
parent/active state. No standalone extern entry-config declaration remains.
IDT and stacks use permanent claims within this companion. The lexical inventory detects declaration/source drift but
cannot infer ownership classes. The [caller review](F4_CALLER_REVIEW.md) covers
all global roots and stack-owned coordinator records, including scoped callbacks,
raw hardware projections, allowed contexts, refusal and retirement. Assembly
remains inventoried as whole files/macros. F4.4 qualification is recorded in the
separate [semantic review](F4_UNSAFE_REVIEW.md).

Host integration tests in `scoped_state_tests` exercise the production cell with
input queue overflow/drain/reuse and allocator/ledger exhaustion, denied nested
access, release/scrubbing and stale-grant rejection. They use bounded metadata
and simulated page bytes, not privileged I/O. Existing compile-fail cell tests
reject escaped borrows and non-Send shared storage. VM memory/input fixtures
exercise the actual adapters and IRQ retirement separately. The
[F4.2 criterion map](F4_CLOSE_OUT.md#f42-criteria) records full regression
qualification on its named source; F4.4 retains the separate semantic review of
every unsafe site. No SMP or emergency Rust access is added.

### Local evidence for the owned-storage migration

On clean implementation commit `c2f30c6`, `cargo xtask test` passed, including
438 kernel host tests, the validation VM matrix, SDK execution, physical allocation
rollback, six protection probes, normal debug/release and recovery boots.
All five `test_memory_access.py` cases and `test_input_irq.py` passed on that same
commit. Their retained manifests identify the source/archive/image and exact IRQ
or refusal proof; the full command log and result manifest are in
`build/f42-scoped-evidence/c2f30c6/`. Memory fixtures are in
`build/memory-access-evidence/1792376337341859000/` and input evidence is in
`build/input-irq-evidence/1792376337341725000/`.

The three new host composition tests, seven cell tests, two compile-fail cases,
16 unsafe-scanner tests, ten memory/input harness tests and two test-wiring tests
passed. Kernel library and validation/fault-feature target Clippy passed with
warnings denied; formatting, Markdown links and the reviewed inventory check
passed. The baseline records two fewer unsafe blocks and explicitly lists 16
raw mutable declarations repository-wide, 11 of them architecture declarations
in the kernel. These counts measure lexical source, not safety or gate completion.


### October 20 GDT/TSS backing slice

GDT and TSS now use permanent one-shot raw CPU claims, with IF and repeat-claim
refusal before writes. This removes two raw mutable declarations without forming
references over CPU-visible memory. The [criterion map and caller review](F4_CLOSE_OUT.md)
record exact remaining architecture, DMA and assembly criteria plus retained tests.
F4.2 remains Partial; this does not complete the every-caller review.


### October 21 continuation and qualification blocker

All seven stacks and IDT now use permanent raw claims inside the BSP architecture
companion; `userspace_entry` scopes
and checks all-four pointer retirement. The [mutable-root caller review](F4_CALLER_REVIEW.md)
covers the coordinator, IRQ, CPU, boot, DMA, assembly and stack-owned records.
Eight table/stack refusals, four retirement refusals and three nested-fault VM
cases passed on clean `9d651ff`, alongside fresh scoped host/compile-fail proof.
The [retained criterion map](F4_CLOSE_OUT.md#october-21-retained-execution-and-blocker)
records five full-run deadline failures and matching starting-source failure
under host contention. At that source, F4.2 remained unchecked and Blocked pending
full reference qualification; F4.4 remained independently open. The earlier Partial
notes describe their dated sources rather than an unperformed current migration.


### October 26 root admission guard

[Explicit static-root records](kernel-ownership.json) now include the newer
feature-scoped growth-provider, AP-parking and isolated VM-device roots; their
[caller contracts](F4_CALLER_REVIEW.md#feature-scoped-ownership-roots-october-26-close-out-review)
record publication, refusal and retention. `cargo xtask test` runs the lexical
root-coverage checker and its negative/capacity/cleanup regressions. Every
initialized literal static declaration is covered, including aliases and host fixtures; external
linker declarations are excluded. Macro static declarations and forwarded static arguments refuse conservatively,
including literal names that
could expand into different ownership scopes. This detects
additions/removals and repeated names, not semantic
ownership changes within an existing root. Field classes and caller review remain
required. The historical qualification blockers above describe their dated
sources; the current decision belongs to the [criterion map](F4_CLOSE_OUT.md).
