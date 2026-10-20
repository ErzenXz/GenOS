# F1.1 boot handoff acceptance

**Implemented, local evidence:** all criteria below pass on clean commit
`dfe9a0b` using `genos-q35-tcg-v4`. The [close-out record](F11_CLOSE_OUT_EVIDENCE.json)
indexes the 19-case VM campaign, 1,621 bounded host fault paths, 32 ABI tests,
22 bootloader tests and successful complete `cargo xtask test` run.
This is a reference-firmware contract, not hostile-firmware containment or
physical-machine qualification. The ABI layout/version is unchanged.

## Criteria checklist and evidence map

Every criterion has retained local evidence. The
[campaign manifests, patches and serial logs](evidence/f1.1/campaign/firmware-grow-stale/manifest.json)
and [full-suite log](evidence/f1.1/full-suite.log) come from that same committed
source. The [artifact index](evidence/f1.1/artifact-index.json) hashes retained
files; [105 full-suite manifests](evidence/f1.1/full-suite-manifests.json) retain
phase identity and outcomes, including 52 CPU-protection profile cases. Paths
inside raw manifests identify the original disposable runs; the index names the
retained copies. No F1.1 checklist criterion remains open for this profile.

| Criterion | Production implementation | Local evidence |
| --- | --- | --- |
| [x] Descriptor count/stride/version, checked ranges, no truncation | `crates/abi/src/boot_memory.rs`: `decode_uefi_map` | ABI tests: extended/unaligned stride, version/truncation, exact 256 capacity, 257 rejection, overflow/alignment/overlap |
| [x] Complete versioned handoff and retained objects | `validate_boot_info`, kernel pre-initialization admission | ABI immutable-failure/adjacency/coverage and initrd slice-size tests; VM count, overlap, cmdline, usable initrd/kernel, retained-object aliases |
| [x] Reserve firmware/kernel/device memory | decoder reserves unknown/runtime/boot-services memory; framebuffer requires complete device coverage | ABI memory-kind/runtime/port-space/PAL tests, framebuffer holes/tails/capacity; VM framebuffer aliases and unmapped device rejection |
| [x] Map growth and stale exit keys | `bootloader/src/firmware_exit.rs`, raw adapter `firmware.rs` | host 1,621 bounded growth/stale/error paths and updated-map revalidation; VM growth, real invalid exit key and combined retry boot |
| [x] Bounded capacity/retry failure | same exit machine | host invalid growth, map capacity, eight-read/four-exit budgets, read/nonstale exit failures; VM capacity and four real stale-key responses without kernel entry |
| [x] Firmware retained-page allocation failure and cleanup | `pages.rs`, ELF/initrd/BootInfo owners | host all three cutoffs, exact predecessor cleanup/reuse and retain; VM allocation-0/1/2 require zero live retained allocations before halt |
| [x] Regression and ordinary boot | `cargo xtask test` includes bootloader library tests | [clean full-suite log](evidence/f1.1/full-suite.log), targeted Clippy and fixture-harness tests |

Retained criterion pointers:

- Descriptor/handoff/device host checks: [targeted test output](evidence/f1.1/targeted.log).
  Actual rejection fixtures include [descriptor version](evidence/f1.1/campaign/loader-version/manifest.json),
  [capacity](evidence/f1.1/campaign/count/manifest.json),
  [retained alias](evidence/f1.1/campaign/initrd-info-alias/manifest.json) and
  [unmapped framebuffer](evidence/f1.1/campaign/framebuffer-unmapped/manifest.json), plus
  [initrd slice-size denial](evidence/f1.1/campaign/initrd-slice-overflow/manifest.json).
- Firmware transition: [growth/stale/regrowth success](evidence/f1.1/campaign/firmware-grow-stale/serial.log),
  [byte-capacity denial](evidence/f1.1/campaign/firmware-capacity/manifest.json) and
  [four actual stale-key rejections](evidence/f1.1/campaign/firmware-stale-exhaustion/serial.log).
- Firmware allocation cleanup: [kernel](evidence/f1.1/campaign/allocation-0/manifest.json),
  [initrd](evidence/f1.1/campaign/allocation-1/manifest.json) and
  [BootInfo](evidence/f1.1/campaign/allocation-2/manifest.json). Each exact serial
  marker requires the live retained-page counter to be zero after real firmware frees.
- [Initial full-suite timeout](evidence/f1.1/concurrent-timeout-manifest.txt):
  a concurrent QEMU run missed the existing 30000-ms `network-without-http`
  deadline. It is retained as a failure, not accepted as evidence of a pass.

The final range review found that a firmware-retained initrd extent could exceed
`isize::MAX`, although the kernel consumes it as one Rust byte slice. Admission
now rejects that size before use. A pure host boundary test and the
`initrd-slice-overflow` VM fixture cover a disjoint, nonoverflowing giant retained
extent; map coverage alone is insufficient. The interrupted isolated full-suite
run is retained separately and not counted as a complete pass. The entire gate
subsequently passed on the final source with the original budgets unchanged.

## Exit and ownership policy

The loader drops filesystem/protocol owners and input vectors before transition.
Kernel, initrd and BootInfo own their UEFI page allocations until all three exist;
failed construction drops predecessors in reverse order. An unexpected kernel
allocation address is freed before rejection. Cleanup failure halts through the
existing raw panic path; it cannot claim successful rollback.

Before the first exit attempt those pages transfer to the handoff. The final map
uses an aligned 65536-byte static loader buffer, with an initial 4096-byte visible
window. BUFFER_TOO_SMALL may grow that window to the exact requested size without
allocating/freeing, including after a stale exit. At most eight map reads and four
exit attempts occur. Impossible/non-growing sizes, capacity overflow, malformed
maps, firmware read errors and non-INVALID_PARAMETER exit failures are terminal.
Each retry decodes the complete new map before submitting its new key; no saved
key/map can become the final handoff after a failed exit.

Only GetMemoryMap and ExitBootServices run during transition. Terminal errors
emit `BOOT_FIRMWARE_EXIT_REJECTED` by direct COM1 and halt without unwinding,
firmware logging, allocation or reset. Retained pages remain reserved on this
terminal path; freeing after an attempted exit is forbidden. Successful exit
still passes the shared decoder and the kernel's independent admission validator.
The map byte budget and 256-descriptor ABI capacity are separate admission limits;
neither permits truncation. Descriptor extensions remain supported within them.

The current serial loader supplies no framebuffer. A future graphics loader must
provide complete MMIO/framebuffer descriptor coverage of the checked backing
extent. Device address provenance means this explicit firmware-map evidence;
this does not authenticate firmware, GOP, DMA or the device itself.

Allocation injection covers the three explicit retained-page boundaries. Final
map storage allocates nothing. UEFI filesystem/pool allocator internals are not
reimplemented or claimed as exhaustively injected. A pool allocation panic takes
the existing fatal halt path. Optional initrd
file-read errors retain the existing fallback-to-empty policy; this campaign
does not claim those typed filesystem errors prevent a handoff.

## Reproduction and retained artifacts

```sh
cargo test -p bootloader --lib
cargo test -p genos_abi
cargo clippy -p bootloader --lib -- -D warnings
cargo clippy -p bootloader --target x86_64-unknown-uefi -- -D warnings
python3 -m unittest discover -s tools -p test_boot_memory_harness.py
# Commit before either command below; both consume clean committed source.
python3 tools/test_boot_memory.py
cargo xtask test
```

VM fixtures patch inputs or firmware-call responses in disposable source archives,
never validation rules or budgets. The stale-key cases submit an incorrect key to
real EDK2, require INVALID_PARAMETER, then exercise the unmodified retry machine.
Growth fixtures force BUFFER_TOO_SMALL without a real firmware allocation; real
firmware still supplies and validates all successful map bytes and final keys.
Three successful cases must reach the ordinary release shell; all rejection cases
must halt alive at their exact boundary without later initialization or panic.
Each manifest records source, fixture, image, serial and reference environment
identity. No remote check or wider hardware support is established by local runs.

## Unsafe review and compatibility

The raw adapter copies only the two firmware function pointers while services are
live. The static map buffer is aligned and exclusively borrowed once by the boot
CPU; bytes are decoded without constructing descriptor references. The final
slice lives in retained loader memory. Page owners free only their exact grants
before transition and are consumed before any exit attempt. Copying uses checked
ELF/source extents or a rounded initrd allocation, with no published destination
reference during initialization. Direct serial operations have bounded polling
and declared registers; fatal CLI/HLT prevents continuation. These assumptions
retain the existing trusted, identity-mapped x86_64 UEFI boundary. The lexical
inventory is refreshed for these source changes and inherited merged C4 source
locations; its source hashes/context records do not certify semantic safety.

Rollback consists of reverting this scoped loader/ABI change; no disk format,
application ABI or persistent-data migration is involved. Stricter framebuffer
admission intentionally rejects unproven addresses that older code accepted.
