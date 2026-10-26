# Opt-in AP discovery, startup and parking

H-SMP remains **partial**. `cargo xtask build-smp` selects the non-default
`smp-park` feature in the loader and kernel. This is a terminal startup experiment,
not a console or multicore scheduler profile. It halts the BSP after all discovered
APs acknowledge parking. Normal builds and `cargo xtask test` retain R1's single
admitted runtime CPU and BSP-only admission gate.

## Implemented boundary

The loader reads the ACPI 2 RSDP from the UEFI configuration table before firmware
exit. Reads must fit ACPI reclaim/NVS descriptors; RSDP signatures/revision/both
checksums, XSDT length/checksum/entry geometry, and the unique MADT length/checksum
are checked. Each table is bounded to 4096 bytes. The loader copies the MADT into
one zero-filled retained page and reserves exactly `0x8000` for the reset-mode
trampoline. Failure before retention drops both owners, including rollback when
the low-page reservation fails. The unchanged BootInfo ABI carries the private
`smp_madt=HEX` command-line field; the kernel requires its complete page and the
low page to be loader-owned extents in the validated final memory map.

The pure MADT parser admits at most four enabled legacy xAPIC CPUs, including the
actual BSP identity. Disabled/online-capable-only records have no startup authority.
Malformed/checksum-invalid/duplicate/broadcast-ID/over-capacity topology, missing
BSP, enabled x2APIC and unsupported LAPIC addresses fail closed before any INIT.
This does not implement hotplug, ACPI AML, interrupt routing or general APIC mode
selection. The MMIO base must match enabled IA32_APIC_BASE in xAPIC mode. NX support
is required before the trampoline sets EFER.NXE.

The BSP copies a position-independent reset trampoline and immutable physical-ID
mailboxes into the reserved low page. It publishes a dedicated permanent AP CR3,
then sends targeted INIT assert, waits at least 10ms, deasserts INIT, waits 200us,
and sends SIPI, waits 200us, and sends the second SIPI. A one-shot PIT channel-2
counter supplies the delays, with bounded polling and restoration of the prior
speaker gate byte on success and exhaustion. The terminal profile owns the PIT;
it does not restore its prior channel-2 programming for runtime continuation.
APIC delivery-status and AP report/park polls have fixed budgets.

Each AP selects its own mailbox using CPUID's physical xAPIC identity before
using a stack. It enters long mode with IF clear on its private 16KiB stack,
installs its own GDT, TSS, IDT and 16KiB emergency stack, and publishes observed
RSP, GDTR, task selector, CR3 and IF through release/acquire state publication.
The BSP verifies those observations against the selected static record. AP UART
access is forbidden: only the BSP prints observations. The initial low-page GDT
has descriptor accessed bits preset because its AP mapping is read-only.

The AP transitions `Prepared -> Starting -> Reported -> Parked`; Starting/Reported
may instead become Failed. No phase can reopen. After Reported the AP waits for
an explicit release/acquire park request, publishes Parked and executes CLI/HLT
forever. Parked acknowledges entering the terminal branch, not a claim to sample
the exact instruction at which a physical CPU is sleeping. Fatal AP IDT entries
halt in assembly without borrowing BSP runtime state. NMI/machine-check recovery,
nested emergency service and post-parking CPU health monitoring are not provided.

## Address spaces and resource lifetime

APs use a separate, permanent page-table tree, not the BSP firmware/runtime root.
It maps only the low trampoline page and the reserved kernel image below 64MiB,
with 4KiB supervisor leaves: text R/X, rodata R/NX, data R/W/NX; both guards around
every AP ordinary/emergency stack are absent. No runtime allocator frame, user
root or device MMIO is mapped into this AP tree. It has no PCID or global mappings.
The APs share this immutable tree; hardware A/D updates never overlap later Rust
entry mutation. The experiment performs no subsequent mapping changes.

AP architecture records, page tables, trampoline and mailboxes are boot-lifetime
reservations. Timeout is not proof of CPU quiescence: no startup retry, stack reuse,
page release or identity recycling occurs after any IPI is issued. Failure records
`resources=retained scheduling=disabled` and halts the BSP. The static footprint is
bounded even after repeated failure attempts, and neither failed nor parked state
can grant a second claim. Loader allocations unwind only before handoff/publication.
The AP mapping may read kernel static bytes but grants no runtime service API;
this is a cooperative development profile, not a new security boundary.

## Run queues and synchronization design (not implemented)

AP scheduling stays disabled until all of the following contracts have code and
negative QEMU evidence. Existing IRQ masks and BSP CpuLocal adapters are not locks.

1. Each admitted execution CPU gets a separately selected `CpuLocal<UserProcess>`,
   `CpuScheduler`, architecture entry/return record, GDT/TSS/IDT and guarded stacks.
   A reviewed CPU identity mechanism must cover Rust and assembly entry without
   consulting the BSP's static aliases. Parking records do not supply that mechanism.
2. Each run queue has a fixed capacity and one owner CPU. A process is either on
   exactly one queue, executing on exactly one CPU, or detached under its lifecycle
   owner. Queue messages carry exact PID/generation and publication epoch; stale
   wakeups, duplicate enqueue and migration after exit cannot regain authority.
   Transfer removes source ownership before publishing destination ownership.
   Full queues return an explicit error without losing the process or its grants.
3. Start with no work stealing. Cross-CPU enqueue uses a bounded mailbox protected
   by an IRQ-safe lock or reviewed bounded MPSC protocol. Process/lifecycle,
   address-space and queue locks have a documented order. Disable local IRQs before
   a spinlock used by that CPU's ordinary IRQ; restore prior IF after unlock.
   NMI/#MC/fatal paths never wait on coordinator locks. Waiting for remote completion
   while holding a lock the target needs is forbidden. Current allocator, VFS,
   drivers, context publication and counters require individual caller audits.
4. Teardown first prevents fresh scheduling/entry, removes queue ownership and
   obtains execution completion from every former owner. Cancellation/timeout is
   not completion. Pending handles, requests, frames and kernel stacks remain
   pinned until the exact instance has retired; generations never wrap into reuse.

## Acknowledged TLB shootdown design (not implemented)

This refines, and does not replace, [TLB retirement](TLB_RETIREMENT.md). There is
no shootdown interrupt, acknowledgement driver or AP unpark path in this slice.

- A per-address-space mutation owner serializes PTE changes with context-entry
  membership. Every root has a nonwrapping generation and active/retaining CPU
  mask. Entry and target snapshot share synchronization: a joining CPU either
  joins the target set or invalidates to the new generation before activation.
- Remove/tighten the leaf, publish PTE writes, then publish a bounded request
  containing exact root identity, generation and range. Shared supervisor changes
  target every CPU that can retain them. Queue saturation keeps the retirement
  pending and frames pinned; it never drops a target. An IPI is only notification.
- The target acquires the request, verifies root/generation identity, completes
  architectural invalidation (initially full local CR3 reload with PCID/global
  translations disabled), then releases an acknowledgement for that generation.
  The owner acquires every target acknowledgement before unlinking/freeing page
  tables, retiring pins, writable reuse, scrubbing or recycling identities.
- Duplicate/stale acknowledgements cannot satisfy a new generation. Exhausted
  generations stop admission. Delayed/lost acknowledgements retain all resources
  and yield an observable timeout/quarantine or terminal stop. An offline/parked
  CPU cannot rejoin until a fresh root and current generation are installed and
  acknowledged. Device DMA/IOMMU completion remains a separate obligation.

Required tests include simultaneous address-space entry/mutation and lifecycle
exit/migration, warmed stale translations and retained frame bytes under delayed,
lost, duplicate and stale acknowledgements, mailbox/queue/counter exhaustion,
offline/rejoin, shared supervisor invalidation, repeated failure and exact cleanup
only after acknowledgement. This is the gate before enabling AP scheduling.

## Verification and limitations

Focused host tests cover MADT malformed inputs, disabled/duplicate CPUs, capacity,
startup ordering/repeated/late transitions, firmware read bounds/checksums and both
allocation failure cutoffs. `python3 -m unittest discover -s tools -p test_smp_harness.py`
checks that missing, duplicate, reordered and false-success serial evidence fails.
`cargo xtask test-smp` requires clean committed source, builds an immutable archive,
and retains source/image/firmware/tool identity, fixture diffs, exact QEMU command
and serial logs in `build/smp-evidence/`. Its separate `genos-q35-tcg-smp-park-v1`
profile runs two/four CPUs, eight-CPU capacity denial and a suppressed AP report.
The existing reference-VM argument helper and BSP-only four-CPU test stay unchanged.

The [retained run index](evidence/h-smp/index.json) identifies clean source
`2cd366e16d4c5e8f98f56b37bcfacf88e9406ca6`: all four SMP QEMU cases pass,
as do 12 topology/state, four loader, six SMP-evidence and eight BSP-evidence
host tests, formatting, strict feature-target Clippy and unsafe coverage checks.

At that source revision, two unchanged locked default full attempts pass host gates
(including 712 kernel tests) and persistence creation/remount, then expire at the original 30,000ms
serial-input deadline before readiness. On the second run, earlier boots reach
readiness at 40,111ms and 31,300ms. The shared host has ten logical CPUs and observed
load 12–15. The [starting revision already retains this timing failure](MERGED_CM_CN_CO_AUDIT.md).
That source revision's default full gate remained red; host timing pressure was
observed, not proof of an exclusive root cause. The change was retained under the
environmental-failure exception; no assertion/deadline was weakened. These dated
attempts do not establish the merged source's full-gate status; the later H-VM
qualification is recorded separately in [the roadmap](../ROADMAP.md).
No physical machine, x2APIC,
CPU hotplug, AP scheduling, SMP runtime synchronization or shootdown qualification
is claimed. Rollback removes the two features and their explicit xtask commands;
default boot policy and BootInfo ABI need no migration.

Sources: [ACPI 6.6 MADT and RSDP/XSDT definitions](https://uefi.org/specs/ACPI/6.6/05_ACPI_Software_Programming_Model.html)
and [Intel software developer manuals, volume 3, multiprocessor initialization](https://www.intel.com/content/www/us/en/developer/articles/technical/intel-sdm.html).
