# F3 dynamic VirtIO TX retirement

> The allocation descriptions below record the earlier driver. The current
> [network pin contract](PERMANENT_DMA.md) also covers both rings and RX.
> Guest verification of this change is pending.

This continuation implements dynamic-driver adoption for one order-0 TX page on
`genos-virtio-net-pci-v1`: one BSP/coordinator, coherent identity-mapped x86_64,
modern trusted VirtIO, no IOMMU/ATS/device translation cache. Queues and RX remain
permanently allocated. This does not close all F3.2 criteria.

## Ownership and ordering

`network_dma::DriverFrames` connects `dma_buffer::PinnedBuffer` to the production
bitmap/grant ledger. Allocate a zeroed kernel Buffer page and acquire one of the
existing four global device-use slots before DRIVER_OK or TX publication. Failed
pin admission frees only that unpublished page; allocation failure touches no
queue. No allocator capacity, quota, queue size or timeout is increased.

The allocation pin conservatively blocks release throughout the driver lifetime.
It is distinct from per-publication byte ownership: `TxQueue` reserves before CPU
writes, publishes with release ordering, and permits the next CPU write only
after exact used-index/descriptor completion with acquire ordering. Completion
never grants allocation release. Timeout, malformed completion or unsolicited
completion quarantines TX before another byte/descriptor write.

Terminal stop sets ready=false, writes device status zero and requires zero
readback within the existing reset budget. On the trusted VirtIO profile reset
stops queue accesses; no device translation context exists to invalidate. The
driver then clears descriptor zero, retires the exact device token, scrubs and
frees the page. A failed internal retirement halts rather than advertising
reclamation. The driver caches stop success/failure: timeout, FAILED, token drop
and late zero never authorize another reset attempt or page reuse. Queues/RX
retain their irreversible permanent claim even on successful stop.

This follows [VirtIO 1.2 device reset, section 2.4](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html#x1-210004), and the reset/descriptor ownership contract
recorded in [DMA ownership](DMA_OWNERSHIP.md) and [TX ownership](TX_QUEUE_OWNERSHIP.md).
It assumes the device follows that contract. It cannot contain arbitrary DMA.

## Criteria and retained evidence

The source tests and [clean-source results](evidence/f3-device/README.md) are
retained in git: native/strict checks, four pinned Miri tests, memory rollback and
all four real power cases passed on `bdc2a8c`. HTTP-enabled network execution also
passed. Full-suite and no-HTTP deadlines remain nonpassing; the result retains
the untouched-baseline serial deadline and failed network comparisons. No
uninterrupted whole-suite or complete network-gate pass is claimed.

| Criterion | Evidence |
| --- | --- |
| Dynamic allocation and exclusive pin before device publication | `VirtioNet::allocate_tx_buffer`, `PinnedBuffer::allocate`; `dynamic_tx_admission_failure_preserves_existing_dma` rejects allocation/pin failures without queue changes. |
| Allocation and global-use exhaustion, exact rollback | `dma_buffer::tests::allocation_and_pin_exhaustion_roll_back_only_unpublished_storage` uses the production ledger, fills all four use slots, preserves existing bytes and reclaims the failed candidate. |
| Completion allows byte reuse, never allocation release | `dynamic_tx_page_retires_only_after_terminal_reset` executes real transmit completion followed by a timed-out second publication; the allocation stays live until terminal reset. Existing full completion regressions remain required. |
| Timeout/FAILED/late completion preserve allocation and bytes | The dynamic driver test checks zero/exhausted reset budgets, late zero, repeated stop/send denial and complete page preservation. Existing reset schedules and malformed/late completion regressions remain required. |
| Reset precedes descriptor unlink, pin retirement, scrub and reuse | `VirtioNet::stop_with`; dynamic driver test checks delayed reset at the final poll, scrub exactly once and no second release. `observed_reset_scrubs_once_and_stale_tokens_cannot_release_reuse` verifies same-address reuse and old-token denial. |
| Drop or adapter denial cannot free/erase storage | `drop_after_unknown_reset_retains_pin_identity_and_every_byte` and `denied_retirement_or_scrub_never_frees_or_erases_storage`, including explicit fixture cleanup after the denial. |
| Real reference-device execution | `tools/test_power.py` requires `FRAME_DEVICE_PINNED device=virtio-tx pages=1` at network admission and `FRAME_DEVICE_RETIRED device=virtio-tx reset=true reclaimed=true` before `POWER_NETWORK_STOPPED` on native shutdown/reboot, followed by exact QMP guest events. Reboot admits a fresh dynamic page. |
| Missing/duplicate/forged/reordered evidence fails | All eleven existing `test_power_harness.py` regressions include both new records in their omission, duplication, forgery and ordering mutations. |

Host driver fixtures use aligned RAM with the production grant ledger and
single-threaded completion injection. They do not execute DMA. Actual QEMU
shutdown/reboot establishes the trusted reference device's success path;
unknown reset/faulted-device schedules remain host-injected evidence.

## Caller audit, compatibility and rollback

The sealed token resides in the TX queue page's CPU-only tail, beyond all advertised descriptor/available/used extents. Layout regressions enforce the extent boundary and unchanged 4096-byte queue size. The sole coordinator uses short field borrows; initialization clears the whole queue only before allocation. No Rust borrow of the dynamic page escapes the driver. Its synchronous raw
writes end before available.index publication. No other consumer receives the
allocation grant, pin or raw address. The sole coordinator excludes concurrent
TX/stop; IRQ handlers signal readiness but never touch page ownership. Allocator
adapter calls enter the existing BSP memory exclusion. Full-capacity memory
probes now precede network initialization in memory-test images, so they still
exercise all four slots even with a real NIC; normal initialization is unchanged.

The new pin consumes one global slot while VirtIO is live, leaving three for
other buffer users. The single 4096-byte dynamic page replaces permanent TX
storage; the descriptor still exposes only its existing bounded 2048-byte extent.
No ABI, network packet or storage format changes. Rollback must remove the driver
consumer before removing the wrapper/adapter and restore permanent TX storage
and the power proof together.

## Remaining F3.2 criteria

- RX/queues retain permanent allocations. Other dynamic drivers need their own
  reference/descriptor retirement proofs; no general reset/restart/removal API
  or contiguous allocation is added.
- Device isolation needs an implemented IOMMU policy, translation invalidation
  and faulted-device evidence. This is missing software, not an external approval
  dependency; descriptor checks cannot substitute for it.
- Physical-device quiescence/cache/bus ordering qualification is **Blocked** on a
  named physical x86_64 machine and device unavailable on this macOS ARM host.
  QEMU x86_64 runs under TCG; no KVM or physical result is claimed.
- SMP retirement remains a future profile obligation; AP admission is disabled.
  See [the acknowledged shootdown contract](TLB_RETIREMENT.md#required-contract-before-enabling-smp).

F3.2 stays unchecked while those criteria lack implementation/evidence. The
complete [F3 checklist](FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence)
keeps previous owner, sharing, mapping, translation and denial proofs separate.
