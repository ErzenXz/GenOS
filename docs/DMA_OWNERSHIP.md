# Existing-device DMA ownership (H-DMA partial)

This slice applies to `genos-virtio-net-pci-v1`: coherent identity-mapped x86_64,
one CPU coordinator, trusted VirtIO device, two eight-entry split queues. The
existing ATA and NE2000 paths transfer host bytes through PIO; NE2000's remote-DMA
registers address onboard NIC RAM, not bus-master host buffers. This H-DMA evidence subset concerns network; the separate
[H-VM profiles](VIRTIO_PROFILE.md) add bounded modern block and console drivers.
USB, graphics and other bus-master devices remain outside this subset.

The [permanent claim](PERMANENT_DMA.md) retains queue/RX storage through
failure, drop and unknown reset completion. `virtio_profile::Startup` now retains
one reset/negotiation attempt per driver owner. Zero/exhausted reset budgets and
negotiation failures consume that attempt. A late zero status cannot authorize
another negotiation, queue reconstruction or reuse. The outer initialization
refusal still precedes discovery and register access. The [F3 TX consumer](F3_DEVICE_RETIREMENT.md) now allocates/pins a separate page before publication and retires it only after observed terminal reset. The [H-VM lifecycle](VIRTIO_PROFILE.md) now permits four same-owner restarts only after observed terminal reset, plus sticky logical removal; general DMA reclamation and physical hot-unplug remain unsupported.

RX descriptors have fixed addresses, full 2048-byte backing extents, WRITE set,
and no chain/indirection/next fields. After validating the complete used prefix,
the driver checks each descriptor against that exact expected metadata before
copying any packet or reposting any buffer. It never follows a supplied address.
Corruption quarantines the whole batch. TX constructs a bounded device-readable
unlinked descriptor. These checks enforce the driver's admitted descriptor
contract; they cannot prevent a device from ignoring that contract.

TX also rejects an advanced used index while idle, before reservation, CPU
buffer writes, descriptor writes or notification. Previously the driver could
accept a preexisting bogus completion as retirement of its next publication.
Publication orders bytes/descriptors/ring entries before available.index with a
release fence; notification retains the existing full fence. Completion observes
used.index **before** the acquire fence, then reads the completion record and
permits reuse only after exact counter/ID validation. RX uses the same acquire
observation and copy-before-release-repost discipline. Interrupts supply readiness,
never completion authority. A bounded recovery poll covers a lost interrupt.

## Local evidence

The [F4.4 review](F4_UNSAFE_REVIEW.md) makes BufferMemory an unsafe implementer
contract: safe construction relies on fresh unpublished allocation and failed
pin admission retaining no authority. Both production and host adapters state
their ledger/ownership obligations; compile-fail coverage rejects a safe impl.
This does not change reset authorization or the DMA profile above.

- `cargo test -p kernel --lib virtio_profile`: seven tests cover reset budget
  exhaustion, delayed completion, feature/status rejection and 32 denied repeat
  attempts after success/failure/late zero without additional config accesses.
- `cargo test -p kernel --lib network_device_under_test`: five production-adapter
  tests include fixed descriptor construction/bounds, irreversible claim failure,
  repeated initialization refusal before I/O, reset-budget exhaustion plus late
  zero with unchanged DMA bytes/rings, and the combined RX/TX completion fixture.
  The latter covers each corrupted RX descriptor field after a valid prefix,
  malformed IDs/extents/indices, duplicate IDs, wrap, coalescing, IRQ arrival while
  draining, lost IRQ recovery, unsolicited idle TX completion, post-publication
  valid/corrupt completions, timeout, late completion and denied later reuse.

The completion fixture uses independent permanently live RAM allocations and
single-threaded injection after the actual TX publication, with and without IRQ
readiness. It avoids concurrent volatile host-memory races. It does not execute
hardware DMA, and cannot establish cache or bus ordering. The reviewed acquire
placement implements the admitted coherent x86 contract; broader visibility
qualification remains open. Retained command logs and exact clean-commit full
suite results are recorded under `build/hdma-evidence/` for this worktree.

Clean implementation commit `9b1904576915fc584dff42b3301a2f2fb93e01e5` passed
`cargo xtask test` on 2026-10-19 in 504.13 seconds, with a clean tree before and
after: 461 kernel, 35 shell and 67 build-tool host tests, the validation/storage
and deterministic network VM matrix, SDK execution, allocation rollback, six
protection probes, normal debug/release and recovery boots. The command log and
hashed result manifest are retained at
`build/hdma-evidence/9b1904576915fc584dff42b3301a2f2fb93e01e5/`.
Removing the idle TX admission check makes the retained regression fail at the
unsolicited-completion assertion (`build/hdma-evidence/idle-tx-mutation.log`).
Production library/kernel Clippy, formatting and Markdown links also passed.

The generated unsafe inventory updates only this item's source entries. Its
remaining repository-wide drift reproduces on the starting commit
`7ce0e7e0111e58a70c939368a46f25273b31ced1`; unrelated entries remain unchanged
rather than being treated as reviewed here. Baseline and current diff logs are
retained in `build/hdma-evidence/`. The existing permanent-claim drop test now
ends the token's scope with the same assertions, removing the inherited
`drop_non_drop` test lint without suppressing it.

## Remaining criteria and rollback

H-DMA stays unchecked. H-VM adds bounded live stop/reset/restart and logical
removal on the trusted TCG reference, retaining the same permanent DMA owner.
Faulted reset/late completion cases retain host fixtures; arbitrary faulted
device visibility/quiescence and physical removal still need qualification. Hardware visibility,
PCI BAR/mapping provenance, physical-address admission, noncoherent DMA/cache
maintenance, IOMMU isolation and SMP require separate qualification. The existing
quarantine policy intentionally retains all allocations on unknown outcomes.
Only the scoped terminal-reset TX consumer may reclaim its dynamic page; queues
and RX remain permanent.

Rollback reverts the driver/profile and associated tests together; no disk,
packet protocol or application ABI migration is needed. No remote CI or physical
machine result is claimed by the host fixtures.
