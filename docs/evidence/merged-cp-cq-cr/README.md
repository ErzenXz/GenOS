# CP/CQ/CR merged-source verification and roadmap audit

Clean unchanged merged commit `da311d3761497fbce8da5d6a8b04f34875753169`
passed `~/.genos-codex/fulltest` (exit 0). The [result](result.json) records
source identity and environment; the [complete log](fulltest.txt) retains
742 kernel tests, 136 xtask tests, all 48 protection groups across four CPU
feature variants, the remaining boot/recovery/SDK/network/console workflows,
and all five modern VirtIO cases. No test failed, was skipped or weakened.
No timing retry was needed. The initial [cache preflight](cargo-cache-preflight.txt)
stopped before tests because the sandbox denied default Cargo registry writes;
the complete run reused an existing writable temporary Cargo cache offline.
The [current VirtIO source manifest](hvm/source.json) confirms clean merged source,
reference-environment agreement and unchanged source after the matrix.

## Newly checked item audit

`git diff 6c172190783ff717a046b7c74fbc457e479d5cac da311d3 -- ROADMAP.md`
contains exactly one transition to `[x]`: **H-VM**. Every criterion in its
checkbox text has retained local evidence, so it remains checked. No checkbox
was reopened. H-SMP and SEC4/SEC5 remain partial and unchecked.

| Checkbox criterion | Retained evidence and exercising tests |
| --- | --- |
| Modern block/network/console profiles and interfaces | [Profile contract and criterion map](../../VIRTIO_PROFILE.md), `SectorIo`, `FrameDevice` and console APIs; production fixtures in `kernel/src/virtio_block.rs`, `virtio_console.rs`, `network_device.rs`, and `virtio_pci_tests.rs` pass in the full log. The [normal VM result](hvm/normal/result.json) and [raw guest trace](hvm/normal/serial.txt) retain block read/write/flush, two distinct console byte challenges, network TX/RX, bounded restart and removal denial. |
| Reviewed specification revision and negotiated features | Contract pins VirtIO 1.2 CS01 and reviewed sections. `virtio_profile` tests exercise exact masks for all three profiles, missing/refused/unexpected features and exhausted startup; driver tests cover actual adapters, malformed completions, quarantine and cleanup. [Current source/environment pins](hvm/source.json) and all five VM results pass. |
| Explicit legacy ATA/PIC labels until replaced and proven | Production `storage.rs` and `interrupts.rs` retain the labels. [Historical normal boot trace](../hvm/full-a6693a3/legacy-normal-debug/serial.txt) retains both labels. The contract and roadmap still explicitly state ordinary filesystem/interactive-console migration is outside the bounded profile. |

All 31 raw artifact hashes in the existing
[H-VM close-out index](../hvm/closeout-index.json) were reverified. The retained
historical tests were inspected for actual assertions and I/O rather than marker
existence alone. The current complete merged-source run repeats the host fixtures
and isolated five-case VM matrix. Physical hotplug, hostile/noncoherent DMA,
general reclamation, runtime SMP and ordinary filesystem/console migration
remain outside this checked profile and retain separate open gates.

The post-run documentation-only commit reconciles H-DMA's stale statement about
all live lifecycle work remaining open, and scopes F5.3's one-CPU statement to R1
runtime scheduling alongside the separate AP parking experiment. Executable
source, dependencies, tests and deadlines are unchanged from the passing commit.
Raw retained captures preserve their original bytes. `index.json` binds every
file in this capsule except the index itself by byte count and SHA-256.
