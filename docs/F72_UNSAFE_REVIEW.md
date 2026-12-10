# F7.2 critical unsafe-path source review

This bounded October 21 F7.2 review originally read the `beda05f` source and
callers listed below, rather
than treating the lexical [inventory](UNSAFE_INVENTORY.md) as semantic review.
Scope is the admitted single BSP, identity-mapped coherent x86 reference and
trusted VirtIO device. It records a bounded author-side review, not independent
review or physical qualification. The merged branch separately supplies
[F4.4 every-site semantic review](F4_UNSAFE_REVIEW.md), including its retained
full regression on the recorded source. That review owns current site coverage;
this document preserves the earlier bounded review and explains integration.
No additional runtime defect was identified in the corrected paths below. The
old RamFs counterexample and its fix are recorded separately. This statement
does not establish that uninspected sites are correct.

## Reviewed obligations and failure containment

| Boundary and exact source locators | Caller, alias and synchronization review | Failure/cleanup and retained evidence |
| --- | --- | --- |
| `kernel/src/userspace.rs::{run_slice,with_current_process,timer_preempt,genos_syscall_rust}`; `kernel/src/context_slot.rs::{ContextSlot::run,ContextSlot::with_current,Publication::drop,Borrow::drop}` | `run_slice` disables IF, admits the return context and derives field pointers from the original stationary process pointer. Its owner reference is suspended while published. Assembly xstate accesses occur outside scoped Rust callbacks. Only the ordinary entry adapters borrow the process, under Process rank and IF clear; the callback cannot return its temporary borrow. The saved IRQ/syscall frame occupies disjoint entry-stack storage. | Nested publication/access refuses before replacing/dereferencing the pointer. Kernel CR3 restoration precedes unpublication and IF restoration. Deferred heap/copy work runs afterward. Host unwind drops retire publication/borrow; kernel faults are terminal. [Mutable-root caller review](F4_CALLER_REVIEW.md#cpu-local-aliases-and-dispatch-lifetime) and [F4 retained cases](F4_CLOSE_OUT.md#october-21-retained-execution-and-blocker) cover reentry, lifetime, omitted retirement and real dispatch. |
| `kernel/src/userspace_entry.rs::{genos_enter_user_context,genos_save_user_xstate,genos_restore_user_xstate,genos_leave_userspace,genos_user_entry_retired,enter}` | The private wrapper's sole production caller is the published `run_slice` callback. Four raw return words belong to the trampoline; no Rust reference covers them. xstate/selectors remain in the stationary supervisor-owned process. The C trampoline saves/restores callee-saved GPRs and flags. Entry stubs save GPRs before helpers clobber them. xstate helpers preserve other GPRs/flags and use RAX only after its save; the kernel target forbids compiler FP/SIMD use. | IF-enabled entry halts. Leave captures RSP/RIP in caller-saved registers, clears all four words and jumps without an intervening Rust call. The wrapper checks retirement before root/publication retirement; restore faults halt. [Four omitted-clear cases and normal execution](F4_CLOSE_OUT.md#october-21-retained-execution-and-blocker) exercise that boundary. |
| `kernel/src/entry_guard.S::{genos_entry_claim,genos_entry_release,genos_entry_terminal,genos_terminal_byte}` | Callers have saved GPRs and cleared DF/AC with IF clear. Helpers may clobber GPRs/flags but not FP state. Raw configuration selects packed TSS IST addresses; no Rust reference covers the backing. Claim writes parent then active before redirecting IST slots. Release restores all five original tops before clearing active last. | Nested/emergency ownership enters assembly-only terminal diagnostics, not subsystem Rust or parent cleanup. UART polling is bounded at 65,536 attempts per byte and stops deliberately on exhaustion. [F1.4 criterion map](F14_RETURN_QUALIFICATION.md#close-out-criteria-and-evidence-map) retains interrupted claim/release schedules and their actual strict-IRET failures; [F4 cases](F4_CLOSE_OUT.md#october-21-retained-execution-and-blocker) retain nested IRQ faults. These are named schedules, not arbitrary recoverable nesting. |
| `kernel/src/paging.rs::{user_leaf,user_page,valid_user_range,copy_from_user,copy_to_user}`; `kernel/src/user_copy.rs::{Plan::new,Plan::resolve}` | A bounded two-chunk plan contains addresses, never borrowed user memory. Every page resolves before the first byte transfer. Root/grant identity, table traversal, mapping pins and effective write authority are checked while one BSP IRQ-masked section prevents teardown/remap/user execution. Volatile byte accesses use supervisor aliases to live pinned allocations. | Overflow, forbidden/missing later pages, oversized ranges and stale roots return failure before transfer. There is no asynchronous cancellation window inside this bounded copy; cancellation/revalidation belongs to the deferred request owner. [Copy-adapter and owner evidence](F4_CLOSE_OUT.md#october-21-retained-execution-and-blocker), [ownership schedule audit](MERGED_BATCH_AUDIT.md#f64-criterion-audit) and [memory evidence](evidence/f3-device/README.md) cover later-page refusal, failed copies, mapping retirement and reuse. |
| `kernel/src/paging.rs::{PhysicalTables,read_entry,write_entry,validate_user_table,release_user_table,release_owned_table}`; `kernel/src/page_table.rs::{TableMemory,read_entry,read_inactive_entry,write_entry,clone_supervisor,release_clone}` | Table access returns copied entries rather than references covering MMU A/D updates. Sources must be live identity-mapped tables; new tables are zeroed and uniquely owned. Inactive reads require a retired private root. Software topology authority and valid source trees remain unsafe caller obligations. Array indices are bounded before raw entry access. | Clone rollback unlinks parent edges before recursively releasing only new table grants; leaf frames remain borrowed. Private teardown validates ownership first, clears edges, retires mapping pins/translations and restores writable scrub aliases before freeing. [Frame-grant criteria/evidence](FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence) retain rollback/exhaustion/stale ownership and exact reclamation. |
| `kernel/src/network_device.rs::{VirtioNet::init,VirtioNet::configure_queue,VirtioNet::prepare_receive_queue,VirtioNet::transmit,VirtioNet::receive,VirtioNet::stop_with,VirtioNet::fail}`; `kernel/src/dma_buffer.rs::{PinnedBuffer::allocate,PinnedBuffer::release_after_reset}` | The coordinator owns one permanent queue/RX claim plus a separately pinned dynamic TX page. Raw queue projections form no covering Rust reference over DMA bytes; the CPU-only allocation record is outside published extents. Release publication precedes available-index/notification; used-index observation precedes acquire. IRQs publish readiness only. TX checks idle used-index before its first write; RX checks the complete bounded prefix and every fixed descriptor before copying/reposting. MMIO validity/coherence relies on the named trusted profile, not an IOMMU proof. | Invalid metadata/timeout quarantines further use. FAILED is not reset authority. Stop clears readiness and requires observed terminal status zero before clearing the TX descriptor, retiring its pin and scrubbing/freeing its page. Timeout/late zero retain the pin and first result; queue/RX claims never release. Allocation/pin failure rolls back only unpublished storage. [Device caller review](F4_CALLER_REVIEW.md#permanent-device-backing-and-hardware-pointers), [dynamic-TX evidence](evidence/f3-device/README.md) and [reset schedule audit](MERGED_BATCH_AUDIT.md#f64-criterion-audit) retain refusal, exhaustion, unknown-reset retention, exact cleanup and actual power/network execution. |
| `kernel/src/ramfs.rs::{RamFs::from_initrd,RamFs::from_bytes,RamFsIter::next_record}`; `kernel/src/main.rs::kernel_main` | Historical F7.2 made the formerly safe raw constructor unsafe. The merge instead preserves F4.4's borrowed-slice `from_initrd`, delegating to the whole-archive `from_bytes` parser. The sole raw conversion remains in the validated boot handoff, whose caller retains the allocation, excludes allocator reuse/mutable aliases and keeps supervisor identity mappings for its lifetime. Numeric bounds do not prove pointer validity. Safe parser callers supply an ordinary immutable byte slice. Parsing borrows only, with checked offsets and a record-work bound derived from the input byte extent. No interrupt-sensitive state or hardware writer owns this archive. | Every declared record validates before any prefix is published. Invalid later UTF-8/length/count yields an empty archive; iterator failure retires remaining work. Abandoning an iterator owns no resource and cannot change archive bytes. The historical raw-call fixture is removed with the raw constructor API. The merge retains six safe F7.2 parser tests and two F4.4 borrowed-input tests (eight current tests). [Old-source counterexample and fresh evidence](evidence/f7.2/README.md) retain the discovered failure and the historical seven-test execution; they do not claim execution of the merged API. |

## Unsafe trait and implementation review

The historical F7.2 inventory contained four `unsafe impl` sites, of which two implemented `Sync`;
there is no explicit `unsafe impl Send` in the inspected repository source.
The fourth site below is host-test-only and does not establish hardware behavior.
The merged F4.4 source has nine unsafe implementations and three unsafe traits,
including PageAllocator and BufferMemory backend contracts; their complete
current records live in the [F4.4 review](F4_UNSAFE_REVIEW.md). The four rows below
retain the bounded historical subset rather than claiming current completeness.

| Site | Reviewed justification and remaining caller obligation |
| --- | --- |
| `kernel/src/scoped_cell.rs: ScopedCell<T: Send>: Sync` | Private storage is dereferenced only after the successful exclusive CAS. Higher-ranked callbacks cannot return the value borrow. Guard release occurs after borrow retirement, including unwind. `T: Send` admits transfer of exclusive access, without requiring concurrent shared value access. This primitive does not supply IRQ, emergency, DMA or SMP subsystem admission. |
| `kernel/src/permanent_dma.rs: PermanentDma<T: Send>: Sync` | One irreversible claim over a static allocation yields a noncloneable/non-Sync token and raw pointers, never a covering value reference. Drop/unwind cannot reissue the claim. `T: Send` permits transfer of the exclusive CPU owner. Raw-pointer dereference still requires the consumer's alias, mapping and device-lifetime protocol; `as_ptr` alone grants no access authority. |
| `kernel/src/paging.rs: PhysicalTables: TableMemory` | Its allocation adapter supplies owned zeroed identity-mapped table frames; release rechecks ownership and is used for unpublished clone rollback. Raw source tree validity and topology exclusion belong to the unsafe clone caller, not a numeric frame address alone. Table read/write functions preserve the trait's raw lifetime/slot obligations. |
| `kernel/src/page_table.rs: tests::Memory: TableMemory` | BTreeMap owns independently allocated arrays, indexes are bounds checked, and the test-owned set distinguishes new tables from borrowed source/leaf storage. This exercises rollback logic without pretending to model MMU writers. |

The trait contract itself is `kernel/src/page_table.rs: TableMemory`: implementations
must supply live uniquely owned storage, zeroed allocation and instance-owned
release; callers supply valid table IDs and slots. The reviewed host/compile-fail
tests for these primitives are retained in the [F4 capsule](F4_CLOSE_OUT.md#october-21-retained-execution-and-blocker).
This review does not claim fresh execution of those historical tests.

## Checklist and scope still open

- [x] Read actual implementations/callers of the critical paths above and record
  owner, alias, interrupt, assembly and failure/retirement obligations.
- [x] Review the historical four explicit unsafe implementations and unsafe table trait,
  distinguishing test-only implementation from production code.
- [x] Link the reviewed obligations to retained positive and refusal/exhaustion/
  cancellation/cleanup evidence, retaining named failures and profile limits.
- [x] Integrate the separate [F4.4 every-site review](F4_UNSAFE_REVIEW.md).
  Changed source still requires reviewed records and targeted integration
  evidence. The lexical scanner does not expand macros or inspect dependencies
  outside the repository; its exclusion rules remain explicit.
- [x] Review the RAM VFS admission fix and its sole raw boot caller, including
  handoff admission, allocation lifetime, immutable aliasing and parser cleanup.
  Execution records remain separately identified in the F7.2 capsule.

The independent full-gate, strict IRET, physical-device and long-run requirements
keep their own roadmap status. A source review does not close those execution
criteria, and a failing execution record is not silently converted into a pass.
