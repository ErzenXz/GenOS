# Owned userspace heap and compatibility extension

ABI 19 has an optional owned-heap extension; image layout remains 2. Calls
0–50 and existing record layouts retain their meanings. Call 51,
`check_compatibility(abi, layout, required_features)`, accepts exactly ABI 19,
layout 2 and a subset of `USER_FEATURES` (currently bit 0, owned heap). Success
is zero. An unsupported ABI, image layout or required feature returns
`USER_ERROR_UNSUPPORTED_VERSION` (`u64::MAX - 5`). Nonzero reserved arguments
return `USER_ERROR_INVALID_ARGUMENT`. Old kernels without call 51 return
`USER_ERROR_UNKNOWN_SYSCALL`; applications must treat that as an unsupported
extension and avoid calls 52–53. Checking compatibility does not allocate or
grant any authority.

This is an experimental, exact-version policy, with no multi-version support
window. Additive optional calls/features can preserve the ABI version when old
records, call numbers and behavior remain valid. Incompatible layout or semantic
changes require a new ABI/layout version or a separately versioned record; call
numbers are never recycled. Build and retain kernel, runtime, linker and programs
as one bundle. Roll back by selecting the complete previous bundle and restarting
processes. A heap, pointer or handle never migrates across reboot. Package version
`0.1.0` is not a compatibility identifier.

Native ELF admission still validates image layout structurally; boot/SDK ELF
files carry no trusted ABI-version note. Applications check their expected
version before using the extension. The internal native-spawn resolver separately
rejects unsupported trusted ABI/layout metadata as `UnsupportedAbi` before
construction. This does not provide version-tagged arbitrary storage launch,
a dynamic loader, or automatic conversion of old images.

## Mapping contract

Call 52, `heap_map(pages)`, allocates 1–32 contiguous virtual pages, choosing the
first available run in `[0x0000400000010000, 0x0000400000030000)`. Each page is
4096 bytes, initially zero, user-readable/writable and non-executable. Frames
need not be physically contiguous. Success returns the first virtual address.
Invalid counts/reserved arguments return `USER_ERROR_INVALID_ARGUMENT`.
Arena exhaustion, fragmentation, the owner quota, or physical/global grant
exhaustion returns `USER_ERROR_UNAVAILABLE`. A failed transaction releases all
its new frames and publishes no heap ownership; existing mappings remain intact.

Call 53, `heap_unmap(address, pages)`, releases an aligned range of 1–32 pages
only if every page is currently heap-owned by the caller. Partial ranges of an
allocation are permitted. Image, stack, guard, out-of-arena, unaligned, overflowing,
unowned and double-unmapped ranges return `USER_ERROR_INVALID_ARGUMENT` before
any mutation. Success returns zero. The same numeric address in another process
names that process's mappings, never the caller's frames. Raw addresses are not
generation-bearing capabilities: applications must end all references before
unmap, and cannot use stale pointers after an address is reused. The runtime's
unmap wrapper is unsafe for this reason.

Each process has a separate 32-bit ownership ledger and a 32-page (128 KiB)
heap ceiling. Heap leaves also consume the existing 64-frame owner quota,
including image, stack, root and page-table frames, and the global grant budget.
The arena shares the existing image/stack leaf table; compile-time assertions
enforce that bound. No heap operation grows the page-table hierarchy or changes
the executable/stack window. There is no lazy paging, sharing, executable heap,
fixed-address placement, in-place contiguous growth or userspace allocator.

Syscall entry saves the exact process context and yields to the coordinator.
Only after switching to the kernel root and unpublishing the entry borrow does
the coordinator mutate heap mappings, with interrupts excluded. Unmap removes
the leaf after CR3 retirement, retires the exact owner/address pin and scrubs
the released frame. Exit, fault and kill use the existing whole-address-space
walker, including heap leaves, before releasing the process. Heap buffers work
with existing bounded copy-in/copy-out calls; a hole anywhere in a copy rejects
the complete copy before writing any destination bytes.

## Evidence and remaining scope

`cargo test -p kernel --lib user_heap` exercises first fit, fragmentation,
capacity, every map failure offset, rollback preserving existing pages, invalid
and foreign ranges, double unmap and independent owner ledgers. Syscall tests
cover exact versions, unsupported versions/features and malformed arguments.

`cargo xtask test-memory` adds real paging/allocation faults at all 32 heap
allocation positions, foreign-owner and active-root denial, double unmap,
zeroed reuse, atomic cross-hole copy rejection and complete frame reclamation.
`cargo xtask test-sdk` builds outside the repository and executes real Ring 3
heap loads/stores, exhaustion, stack/guard denial, double unmap, stale-buffer
rejection and zeroed reuse; it leaves a live heap leaf at exit and checks the
exact allocator baseline after process cleanup. Its required heap marker is
separate from the older SDK greeting marker.

These are bounded local proofs. Version-tagged image admission, general storage
launch and sustained multi-process heap-pressure qualification remain open.

Retained local runs on clean `6dc52d6178f0e80b346a7fb151c4e3929283de70`
(2026-10-19, `genos-q35-tcg-v4`, reference environment matched) passed:

- `cargo xtask test-sdk`: `build/validation-evidence/1792371955987983000/serial-sdk/`;
  serial SHA-256 `2bc2d8b80496afc8c0459dcf6edfa372169bcdca38a52169af63db1c5d40482c`.
- `cargo xtask test-memory`: `build/validation-evidence/1792371985936980000/serial-memory/`.

Each directory retains its manifest, serial transcript and QEMU stderr. The full
suite is required on the committed final change; these two runs establish only
their named heap, paging and SDK paths, with no remote-check claim.
