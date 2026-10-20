# F1.1 boot handoff acceptance

Status: implementation complete; committed VM/full-suite evidence pending.
This is a reference-firmware contract, not hostile-firmware containment or
physical-machine qualification. The ABI layout/version is unchanged.

## Criteria checklist and evidence map

Each criterion must have retained local evidence before F1.1 is checked.
Evidence will be retained in `docs/evidence/f1.1/` after committed-source runs.

| Criterion | Production implementation | Required local evidence |
| --- | --- | --- |
| Descriptor count/stride/version, checked ranges, no truncation | `crates/abi/src/boot_memory.rs`: `decode_uefi_map` | ABI tests: extended/unaligned stride, version/truncation, exact 256 capacity, 257 rejection, overflow/alignment/overlap |
| Complete versioned handoff and retained objects | `validate_boot_info`, kernel pre-initialization admission | ABI immutable-failure/adjacency/coverage tests; VM count, overlap, cmdline, usable initrd/kernel, retained-object aliases |
| Reserve firmware/kernel/device memory | decoder reserves unknown/runtime/boot-services memory; framebuffer requires complete device coverage | ABI memory-kind/runtime/port-space/PAL tests, framebuffer holes/tails/capacity; VM framebuffer aliases and unmapped device rejection |
| Map growth and stale exit keys | `bootloader/src/firmware_exit.rs`, raw adapter `firmware.rs` | host growth/retry combinations and updated-map revalidation; VM growth, real invalid exit key and combined retry boot |
| Bounded capacity/retry failure | same exit machine | host invalid growth, map capacity, eight-read/four-exit budgets, read/nonstale exit failures; VM capacity and four real stale-key responses without kernel entry |
| Firmware retained-page allocation failure and cleanup | `pages.rs`, ELF/initrd/BootInfo owners | host all three cutoffs, exact predecessor cleanup/reuse and retain; VM allocation-0/1/2 require zero live retained allocations before halt |
| Regression and ordinary boot | `cargo xtask test` includes bootloader library tests | clean committed full-suite run, targeted Clippy and fixture-harness tests |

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
reimplemented or claimed as exhaustively injected. Their failures cannot publish
a kernel handoff; the existing fatal panic path remains terminal.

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
retain the existing trusted, identity-mapped x86_64 UEFI boundary.

Rollback consists of reverting this scoped loader/ABI change; no disk format,
application ABI or persistent-data migration is involved. Stricter framebuffer
admission intentionally rejects unproven addresses that older code accepted.
