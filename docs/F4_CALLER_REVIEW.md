# F4 mutable-object caller review

This review follows each production object group in the
[mutable-global map](UNSAFE_INVENTORY.md#mutable-kernel-globals-f42). Function
names below are source locators; line numbers change during module extraction.
The default profile covers the single admitted BSP and the current coherent,
identity-mapped, trusted-device reference. The separate growth-provider, AP-parking
and isolated VM-probe roots are reviewed below under their own feature scopes. It does not qualify SMP, general device
removal, noncoherent DMA or every unsafe operation under F4.4. Retained execution
belongs in the [F4 criterion map](F4_CLOSE_OUT.md); this document records the
caller obligations that those tests exercise, rather than claiming new runs.

## Scoped coordinator and IRQ state

| Object and owner | Actual callers and alias boundary | Context, refusal and retirement |
| --- | --- | --- |
| `memory::STATE` | `kernel/src/memory.rs::{with_state,with_ready_state,with_memory,with_allocator}` are private. Initialization, allocation, grant/owner lookup, shared-mapping registration, device pins and release all pass through them. The allocator and ledger remain in the same owned cell. Public results are values/grants/tokens, not state references. | `with_state` masks IRQs before admitting Memory rank. No callback enables IRQs or dispatches. IRQ/emergency callers are forbidden. Busy/order refusal halts before a state dereference; use before ready and repeated initialization have separate terminal phase refusals. The cell borrow and rank retire before prior IF is restored. `boot_started` is irreversible, including failed boot construction; grants have their separate checked owner/release protocol. |
| `input_hw::STATE` | `kernel/src/input_hw.rs::with_input` alone borrows it. Coordinator callers configure, poll, pop/peek and observe copied mouse/depth values. `interrupts::{genos_irq1_rust,genos_irq12_rust}` call the keyboard/mouse adapters; `shell` calls polling. `read_controller` receives no state pointer. | Masked Input rank admits coordinator and ordinary IRQ contexts. IRQ consumes at most one matching-source byte; polling consumes at most eight. No callback waits for input, enables IF or retains a state reference. Busy/order failure halts; borrow retires before IF restoration. Emergency assembly never invokes this adapter. |
| `network::NETWORK` | `kernel/src/network.rs::with_network` wraps every public observation/mutation, including initialization, async start/poll/cancel and power stop. The `NetworkStack` owns its device. Owned completion records and copied snapshots leave the callback; user response buffers are caller-owned. | Network rank forbids ordinary IRQ entry and recursive/inverse ranks. IF is preserved so device IRQ readiness can arrive. No callback dispatches another kernel thread. IRQ handlers touch only readiness atomics, not stack/device state. Busy/order refusal masks IF and halts. Initialization consumes `init_started` before discovery even if no device is available. Cell/rank retire after the synchronous operation. |
| `storage::STORAGE` | `kernel/src/storage.rs::with_storage` owns the buffer, recovery candidate, ATA port pair and mount phase. Mount/restore/commit/rollback all use this adapter. ATA I/O helpers take the owned port pair explicitly. Restore closures borrow only the caller's VFS/snapshot during the storage callback. | Storage rank forbids ordinary IRQ entry and recursive/inverse ranks. Bounded PIO polling preserves caller IF. Busy/order and repeated mount are terminal, before renewed I/O. The mount attempt is consumed even on failure. No buffer/port reference escapes. Commit failures restore the RAM view before quarantine status becomes visible; scope retirement does not imply successful persistence. |
| `runtime::VFS_ROLLBACK` | `kernel/src/runtime.rs::with_vfs_rollback` has one production caller, `RuntimeCoordinator::mutate_vfs`. It holds the snapshot scope through capture, mutation, storage sync, optional restore and status publication. The VFS is coordinator-owned and passed by exclusive borrow. | No IRQ handler calls `mutate_vfs`. Callbacks do not dispatch or enable IF; they can enter the storage scope. Reentry returns Busy before access, then masks IRQs and halts with `VFS_TRANSACTION_REJECTED`. `VfsSnapshot::with_snapshot` bounds the saved borrow; no snapshot or VFS reference leaves the callback. Failure restores the original view or uses the storage restore path, then releases the cell. |
| `entropy::ENTROPY` | `kernel/src/entropy.rs::fill` is the sole adapter. The production caller is the fixed-size boot entropy probe in `kernel/src/main.rs`. Output is caller-owned and no generator reference leaves the callback. | No IRQ/emergency caller exists. The cell does not mask IF; reentry returns `Error::Busy` without waiting or dereferencing state. Source instructions have bounded retries and output limits. Errors do not publish partial output. The cell releases on return/unwind; this is not a claim that unsupported hardware supplies entropy. |

`ScopedCell::try_with` in `kernel/src/scoped_cell.rs` owns the only value
dereference after a successful CAS. The higher-ranked callback disallows a
returned value borrow; owned results may escape. Its guard releases after that
borrow ends, including host unwinding. `T: Send` is required for the `Sync`
implementation. Adapters supply execution context and hardware policy; the cell
does not grant either. See [coordinator access](COORDINATOR_ACCESS.md),
[memory access](MEMORY_ACCESS.md) and [input ownership](INPUT_OWNERSHIP.md).

## CPU-local aliases and dispatch lifetime

`kernel/src/cpu.rs::BSP` is the only runtime CPU record. There is no AP accessor
or alternate CPU selector. The following static references are aliases into its
fields, not additional mutable objects.

| Field / aliases | Caller and alias review | Failure and retirement |
| --- | --- | --- |
| `current_process` / `userspace::CURRENT_PROCESS` | `userspace::run_slice` disables IF, validates the initial frame, derives one original process pointer, and calls `ContextSlot::run`. The caller's exclusive process borrow is suspended throughout publication. The only borrow adapter is `with_current_process`, called by timer preemption, process-local exception handling and syscall dispatch. It requires IF clear and Process rank. Assembly captures/restores xstate outside all Rust callbacks. Field pointers derive from the same original publication pointer. | `run` CAS rejects a second publication before invoking its trampoline callback or replacing the original pointer. `with_current` refuses a second mutable borrow before dereference and its callback cannot return a reference. The assembly entry guard rejects nested/emergency Rust entry. `run_slice` returns to the coordinator stack and activates the kernel root before the publication guard clears the pointer; prior IF is restored afterward. Deferred heap work, timer-fault reporting and preemption copy-out run only after retirement. Host unwind guards restore publication/borrow state; kernel panic remains terminal. |
| `paging` / `paging::CPU_PAGING` | `paging::{init_protected_address_space,seal_kernel_mappings,activate,activate_kernel,publish_active_root}` own hardware publication. `CpuPaging` exposes addresses and phase observations, never table references. `activate` checks the live root grant. CR3 is written with local IRQs masked, then read back before updating the atomic record. Bootstrap permission changes require the supervisor root and occur before sealing. | Invalid/unobserved roots do not publish metadata. Reinitialization and reopening a sealed root are denied. A post-write mismatch halts before IF restoration or frame reclamation. `activate_kernel` reloads the permanent kernel root before inactive private-root destruction; PCID and global translations are disabled in boot setup. Atomics do not replace root/grant authority or an SMP TLB acknowledgement protocol. |
| `execution` / `arch::EXECUTION` | `arch::{with_execution_scope,with_irq_context}` are the hardware adapters. `ExecutionState::try_with` admits strictly increasing ranks in separate coordinator/IRQ rank sets. Ordinary IRQ permits only Process, Input and Clock. `try_irq` requires masked entry and refuses nested IRQ. | One CAS attempt, no spinning; rejected callbacks never run. RAII removes only the acquired bits on return/unwind and preserves an interrupted coordinator's ranks. The adapters preserve caller IF; memory/input/clock/process additionally require masking. Emergency paths never call Rust policy. Policy observations do not authorize subsystem value access. |
| `interrupts.clock` / `interrupts::CLOCK` | `interrupts::with_clock` masks IF and admits Clock rank; `ticks`, fallback tick and `genos_irq0_rust` use this adapter. Clock operations return numbers and perform no context dispatch. | Recursive/forbidden access halts before another clock borrow. Clock/rank retire before prior IF restoration. Hardware tick publication and fallback progression share this one clock; raw IRQ counts do not drive scheduling. |
| `interrupts` counters / `interrupts::{TICKS,KEYBOARD_IRQS,MOUSE_IRQS,NETWORK_IRQS}`, `arch` latency aliases | Ordinary IRQ Rust adapters increment atomics and acknowledge the controller; diagnostic observers load copies. Validation-only IRQ/masked timing recorders use the same CPU record. There is no mutable counter-reference API. | Counter observation grants no process/device authority. Timing reset uses atomic swaps; no allocation or cleanup lifetime is attached. These atomics do not admit AP execution. |

See `kernel/src/context_slot.rs`, `cpu_local.rs`, `cpu_paging.rs` and
`execution_state.rs` for rejection, repeat, unwind, capacity/rank and scoped
borrow tests, and the [CPU-local contract](CPU_LOCAL.md) and
[IRQ guard evidence](IRQ_GUARDS.md) for real entry schedules.

## Stack-owned mutable objects

`main` constructs `TaskRegistry`, `ProcessManager`, `RamVfs` and `PersistentFs`
and transfers them once into `RuntimeCoordinator`. `shell::run_terminal` owns
that coordinator and its terminal/editor/transport state on the admitted BSP;
only coordinator methods receive exclusive mutable borrows. IRQ paths have no
pointer to it. Bounded event/request/snapshot values are copied across interfaces;
pending completions must match the exact process incarnation/request before a
mutation. Persistent VFS writes additionally hold the global rollback scope.

`userspace_state::ManagedProcess` owns its process, pending records and typed
registries. Process construction owns inactive mappings in `userspace_image`;
`PrivateProcess` transfers the built child only after fallible admission.
`userspace_lifecycle` revokes pending authority and local resources before frame
reclamation; failed reap copy-out retains the child/handle. The direct record-owner
probe exercises registry exhaustion/denial, pending read cancellation, preserved
request/generation sequences, stale-copy rejection and idempotent frame cleanup.
Only `run_slice` temporarily suspends the owner reference behind ContextSlot.

Protocol/device/cache/request objects are fields of these owners or of the
network/storage cells, not additional published aliases. Their local parser,
request and I/O buffer borrows end synchronously. The dormant display owns no
runtime/storage authority; framebuffer buffers remain caller-owned under the
[framebuffer contract](FRAMEBUFFER_OWNERSHIP.md). Immutable views can outlive a
single rendering call only through ordinary owner lifetimes, never a mutable
global borrow. Boot parser/temporary table-builder locals are boot-only; IRQ
frame locals are IRQ-shared only through the normalized entry frame lifetime.
Emergency diagnostics use assembly scalars and port I/O, never these Rust owners.

## Immutable boot publication and counters

`userspace::{PROGRAM_STORAGE,INIT_IMAGE,SHELL_IMAGE}` use `boot_image::ImageSlot`.
The registration functions accept only immutable `&'static [u8]`; init/shell
registration also validates the native image before publication. `ImageSlot`
claims once, stores length, then publishes an `AtomicPtr` with release ordering.
Readers acquire the pointer before length and can construct only an immutable
slice. Pending publication returns `None`, never waits; repeated publication
cannot replace bytes or length, even after an empty publication. Static source
bytes outlive every process. Image validation and executable authority remain
separate from this storage contract.

The userspace counters/flags from `PROBE_PASSED` through
`PROCESS_HANDLE_GENERATIONS` are scalar atomics, saturating diagnostic counters
or a generation sequence. Their callers are coordinator accounting and the
ordinary current-process entry adapters; none hands a reference to counter
storage to assembly, user space or devices. Diagnostic totals grant no authority.
`PROCESS_HANDLE_GENERATIONS` and `stored_program::NEXT_GENERATION` are authority
sequences: their checked allocation rejects terminal exhaustion rather than
wrapping, and cleanup does not reset spent generations. Smaller diagnostic
atomics may wrap; that does not mint a handle or replace process identity.
`NEXT_DYNAMIC_PID` is not by itself process identity: process slots/incarnations
and typed registry validation remain required. See `process_handle.rs`,
`stored_program.rs` and the process lifecycle/handle contracts.

## Permanent device backing and hardware pointers

`network_device::VIRTIO_DMA` permanently backs the VirtIO queues and RX buffers;
the production TX buffer is a separate order-0 granted page with an exclusive
device pin. These are the current host-memory bus-master allocations. ATA and
NE2000 use PIO; NE2000 remote-DMA addresses onboard
NIC RAM. `NetworkDevice::discover` claims permanent storage before discovery or
MMIO. The noncloneable, non-Sync `DmaClaim` moves into the coordinator's
`VirtioNet`; moving/dropping the token never moves/frees its static allocation
or releases the claim. `as_mut_ptr` returns a raw payload pointer, never a
Rust reference covering device-mutated bytes. Queue and RX buffer projections stay
inside the permanent allocation; TX descriptors publish the separately pinned page.
The CPU-only TX allocation record is outside device-visible extents. All
published addresses rely on the admitted identity map,
coherent x86 and trusted device. The permanent wrapper is not a physical-address
translation, BAR-admission or IOMMU implementation.

`VirtioNet::{init,configure_queue,prepare_receive_queue,transmit,receive}` are
the raw-pointer consumers. Init resets/negotiates before clearing/publishing
queues and consumes one startup attempt. CPU publications order bytes and
descriptors before release of available.index and full-fence notification.
Completions read used.index, acquire, then validate bounded completion metadata.
RX validates the entire prefix and exact fixed descriptors before copying;
copy finishes before release repost. TX rejects unsolicited idle completion,
reserves its sole buffer, and reuses only after exact completion validation.
Invalid metadata/timeout quarantines the instance; late completion grants no
reuse. IRQ records only atomic epoch/pending readiness.

`stop_with` marks the device unready before bounded status-zero polling and
retains its first result. `retire_failed_virtio` drops a failed owner only after
observed reset; timeout retains the owner so power stop cannot mistake it for
an absent device. Both outcomes retain the permanent queue/RX allocation and
claim forever. On
observed terminal reset, `stop_with` clears the TX descriptor before retiring its
pin and releasing/scrubbing the dynamic TX page through `DriverFrames`. Reset
timeout retains that pin/page, including after a later zero status; the first
stop result is final. `fail` sets FAILED without claiming quiescence. There is
no queue reconstruction or live restart path. This retirement policy applies to
the trusted coherent reference device; unknown reset never authorizes reuse.
The remaining wider hardware qualifications
in [DMA ownership](DMA_OWNERSHIP.md) remain open independently.

## Architecture and assembly boundary

`arch::BOOT_CLAIM` owns irreversible BSP/table/controller phases.
`cpu::BSP_ARCH` selects one permanent `arch::Architecture` companion containing
tables, all seven claimed stacks, entry state and user-return words. No Rust
reference covers the entire companion; raw field projections and shared layout
offsets preserve its disjoint hardware/assembly ownership. Each phase
adapter rechecks the BSP identity. `STACK_GUARDS_READY` publishes only completed
guard setup, not mutable stack authority. Table/stack backing, packed TSS fields,
page isolation and one-shot raw claims are reviewed with their implementation
in [F4 close-out](F4_CLOSE_OUT.md). Live hardware stacks cannot be modeled as
ordinary `&mut [u8]` callback values: RSP/hardware writes continue after boot.
Stack diagnostics use assembly MOV to sample usable stack word bits under the
masked BSP policy, without constructing typed references over live frames,
padding or moved values. Guard pages are excluded; NMI/fatal paths do not return
to resume a partially interrupted sample.

`entry_guard.S` accesses `BSP_ARCH.entry.{config,parent,active}` through
checked Rust layout offsets, with no Rust value-reference API. `arch::init_gdt`
publishes the configuration
using raw packed-TSS field addresses and permanent stack tops, once before entry
admission. Thereafter only assembly consumes config and mutates parent/active
and the five IST slots. `genos_entry_claim` checks active before Rust entry,
writes parent then active, then redirects all five slots to the terminal stack.
Nested entries and double fault print through fixed assembly and halt. They
never enter Rust or reclaim a parent frame. `genos_entry_release` restores all
five original tops before its final active=0 write. An NMI at an intermediate
claim/release step is terminal while ownership remains active. The global symbol
layout and active-last order are hardware ABI obligations, not Rust references.

The `userspace_entry` assembly trampoline owns
`BSP_ARCH.user_return.{rsp,rip,xstate,segments}` through checked layout offsets from
`genos_enter_user_context` through `genos_leave_userspace`.
`run_slice` is the sole production caller of the private `entry::enter` wrapper.
Its checked ContextSlot
publication happens first, so recursive dispatch fails before overwriting these
words. xstate/selectors point into the stationary current process; return RSP
points into the suspended coordinator frame and return RIP is the fixed linked
label. User-origin entry captures xstate/selectors before Rust borrows the
process; restore happens after that borrow ends. Kernel-origin IRQ never uses
these helpers. Unexpected save/restore faults follow terminal kernel-fault
policy. Leaving userspace loads return RSP/RIP into caller-saved registers,
clears all four consumed words, then restores the saved coordinator RSP and
jumps to the saved RIP. The C trampoline returns no value, its epilogue restores
callee-saved GPRs and flags, and no Rust call intervenes between destination
capture and jump. No returned Rust reference covers these words.

`entry::enter` refuses IF-enabled access before entering the trampoline and
checks the assembly-only `genos_user_entry_retired` observation immediately
after return. A nonzero backing word halts with
`USER_ENTRY_RETIREMENT_REJECTED policy=halt` before root/publication retirement;
the check reads word bits without dereferencing a consumed pointer. The
`tools/test_user_entry_retirement.py` fixtures omit exactly one clear at a time,
preserving the complete production wrapper/checker and first real Ring 3
dispatch. Their validator requires real ELF construction and ordered boot,
arming and terminal records; malformed, duplicate, reordered and continuation
records are rejected by the harness tests. Execution evidence must be retained
in the criterion map before claiming those fixtures passed. This document alone
records the table/stack and complete-caller obligations; execution qualification
is recorded separately in the criterion map. No
Linux/KVM, physical-machine, independent-reviewer or multi-day dependency
prevents the remaining engineering work on the current TCG host.


## Feature-scoped ownership roots (October 26 close-out review)

The [checked root records](kernel-ownership.json) include all initialized Rust
statics, aliases, feature-gated roots and host-test fixtures. `python3
tools/check_kernel_ownership.py` compares declaration occurrence counts against comment/literal-aware
source tokens and refuses missing, stale or duplicate records and statics in macro definitions/arguments. It does not infer
interior mutability, cfg reachability or field/caller correctness. Composite
`cpu::BSP`, `BSP_ARCH` and `smp::APS` retain their field-specific classes here;
assembly-owned fields remain covered by the architecture review. External linker
symbols have no initializer and stay in the separate unsafe-source review.

`growth_provider::NEXT_FILE_ID` is a coordinator-owned, boot-lifetime atomic
authority sequence shared by every unmounted candidate instance. `allocate_id`
uses checked `fetch_update`: zero and the terminal generation refuse without
wrapping. Provider open spends an ID before publishing a file slot. Failed open,
owner cleanup, unmount and reinitialization never reset the sequence. IDs grant
no authority without the provider's exact file/owner lookup. Only copied integers
leave this root. `growth_provider_tests` covers cross-mount stale IDs, terminal
exhaustion, owner/pool exhaustion and cleanup without I/O. This feature remains
an unmounted candidate; the classification does not promote its storage support.

`smp::TABLES` is boot-only publication in the opt-in terminal `smp-park`
experiment. The BSP checks IF, handoff/topology and xAPIC admission, then consumes
one permanent raw claim before preparing a separate AP root. IPIs occur after
publication; Rust never accesses the entries afterward. Hardware A/D writes do
not authorize another Rust borrow. The page tables, low trampoline/mailboxes and
private AP backing are permanently retained on success and every failure.

`smp::APS` is a composite boot-startup owner, outside the BSP runtime. Identity,
phase, reports and park requests are cross-CPU atomic handshakes. BSP release
publication precedes each AP's acquire identity/phase check; release of the report
phase precedes BSP report reads, and park request/acknowledgement uses the same
protocol. Each AP's architecture backing has one irreversible claim after exact
APIC identity admission; only that AP initializes its disjoint GDT/TSS/IDT with
IF clear and raw projections. Its normal stack is AP-owned, while the private
emergency stack/fatal IDT is emergency-safe terminal assembly backing. No Rust
reference covers live stacks or hardware-written tables. Duplicate claims,
invalid reports and bounded IPI/report/park timeouts halt with backing retained;
APs never enter BSP scheduling, allocator, device or process owners. The
[AP parking evidence](SMP_PARKING.md) qualifies only its stated experiment, not SMP
runtime mutation or reclamation.

`virtio_vm_probe::{BLOCK,CONSOLE}` are coordinator-owned permanent device backing
in isolated `hvm-test` images. `block` and `console` consume their respective raw
claims before constructing local polled device owners. Their unique payload
borrows are confined to those local lifetimes; no IRQ handler shares transport
selectors or queue state. Initialization/I/O/timeout/reset/removal follow the
production device state machines. Dropping a local owner or claim never frees or
reauthorizes permanent DMA backing, including failed reset. `run` always halts
before ordinary network/runtime startup. The retained [modern VM device
campaign](evidence/merged-cp-cq-cr/README.md) covers real reset/restart/removal;
classification grants no broader device profile.
