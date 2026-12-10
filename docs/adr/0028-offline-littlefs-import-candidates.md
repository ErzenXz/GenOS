# ADR-0028: Publish offline littlefs import candidates separately

- **Status:** Proposed; implemented host slice, pending integration review.
- **Date:** 2026-10-26
- **Decision owners:** storage/build-tool maintainers
- **Related roadmap:** S2.3; does not close S2.2 runtime routing.

## Decision

Add feature-gated `migrate-data` and `verify-migrated-data` to xtask. Independently
decode the retained GFS2 source, preflight its entire namespace, populate the
pinned littlefs provider, drop it and reopen through a read-only adapter. Enumerate
the complete target tree and compare every path, kind, length and binary payload
before no-replace publication of a separate candidate image. Never select it or
change the source. Existing GFS2 recovery selection remains unchanged.

Use an explicit `GENOS-MIGRATION 1` envelope and partition type `0x7d`, distinct
from legacy writable/read-only types. The envelope identifies GFS2 v3 as source,
littlefs on-disk 2.1 as target, geometry, policy/features, absent metadata, source
SHA-256 and embedded source namespace-manifest length/SHA-256. Its body has a
SHA-256 corruption checksum; none of these values authenticates the operator.
Verification requires the exact canonical envelope, zero reserved bytes and the
original source identity before mounting the target. Unknown versions fail closed.

The fixed 8 MiB candidate has a partition beginning at LBA 64, a 4096-byte header
region, 384 KiB source-manifest region and a remaining 4096-byte-block littlefs
volume. Header/manifest padding is zero. The complete source manifest preserves
legacy order and spelling; littlefs enumeration order is provider-defined.
Migration compares full path identity rather than requiring equal directory
iteration order. It accepts the legacy case-insensitive ASCII namespace only
when parents have exact spelling, refusing incompatible parent spellings before
candidate writes. The provider remains case-sensitive; a future guest router
must enforce the declared namespace policy before activation.

Build the candidate in bounded host memory (8 MiB plus bounded source, manifest
and readback copies) before touching the destination directory. Device flushes in
this in-memory construction are not host durability. The existing publication
protocol writes/syncs a private file, reopens and verifies it, checks exact bytes,
links without replacement, unlinks the temporary name and syncs the directory.
Only this host publication acknowledges the candidate artifact. An error after
publication reports uncertain acknowledgement. Stop every writer and retain
exclusive offline ownership of source, candidate and directory throughout.

## Alternatives and consequences

In-place conversion risks the only source; activation would require guest routing
and a cross-format authority contract that do not yet exist. Copying a host tree
would mix host metadata/case behavior into the filesystem contract. A separate
image with its source manifest makes a real importer testable without granting
activation authority. Existing quotas preflight at most 1023 source entries plus
the synthetic `/USER` directory (1024 non-root entries total), 1 MiB per file,
32 MiB aggregate and 255-byte paths; the actual source decoder still admits
only GFS2's 30 persistent entries, 512-byte files and 64-byte paths. The fixed
candidate can exhaust before the broader comparison quotas, and must then refuse.

The optional `growth-import` feature depends on the existing local kernel library
with `growth-provider`, compiled from pinned sources using installed clang/ar.
There are no new registry dependencies, unsafe sites, syscalls or normal-kernel
feature changes. Full-suite checks explicitly enable the host importer feature.
The implementation and tests exceed the roughly 500-line reviewability signal:
envelope validation, real conversion and complete readback belong in the same
publication path, and each must have refusal, interruption and cleanup coverage
before that path can publish a candidate. The CLI harness and execution records
are retained alongside that coupled slice.

## Compatibility, rollback and verification

Old kernels do not identify the `0x7d` partition as GFS2. Keep candidate media
outside normal/selected VM commands; no selected littlefs boot is implemented.
Rollback uses the retained source with existing read-only GFS2 recovery. Removing
these commands leaves unchanged legacy data and optional candidate artifacts;
there is no automatic reverse conversion and no unsupported metadata is dropped.

`storage_import_tests.rs` exercises real import/reopen, envelope corruption,
unsupported names/quotas, full media, before/after device errors, extra/mismatched
entries and repeated process cuts at every publication checkpoint. The independent
Python source fixture and actual CLI exercise binary/empty/nested data, malformed
source/target, overwrite/alias denial and cleanup. Target reopen uses the same
pinned C decoder, so independent littlefs inspection, richer metadata, guest
routing, activation recovery, actual downgrade conversion and physical cuts stay
open in the [S2.3 evidence map](../STORAGE.md#s23-acceptance-checklist).
