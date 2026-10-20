# ADR-0022: Select retained GFS2 recovery images explicitly

- **Status:** Implemented, local evidence; S2.3 remains Partial.
- **Date:** 2026-10-20
- **Decision owners:** storage/build-tool maintainers
- **Related roadmap:** S2.3
- **Supersedes:** None; ADR-0008's new-provider migration remains unimplemented.

## Context and decision

Raw GFS2 backup/restore already preserves the old image and creates a separately
named read-only recovery image. An operator still needs an interruption-tested
way to select that image without rewriting the normal volume or treating an
incomplete migration artifact as authority. Introduce an explicit offline
`select-data SOURCE CANDIDATE SELECTION` and `run-selected SELECTION` interface.
The [storage contract](../STORAGE.md#versioned-gfs2-recovery-selection-s23-prerequisite)
defines its exact grammar and failure behavior. This is a prerequisite for future
migration, not an importer or a replacement for ADR-0008's independent new-provider
decoder, metadata manifest, quota and downgrade qualification.

One trusted offline operator owns both images and the selection directory during
selection and the selected boot. The source and candidate are canonical regular
images bounded to 8 MiB. Sync both image files/names, bind them to SHA-256 identities,
and compare their complete independently decoded recovered namespaces. Require
read-only GFS2 partition type `0x7e` for the candidate. Never modify either image.

A bounded record has envelope version 1, format GFS2 v3, zero feature flags,
nonzero revision, two absolute path/hash pairs and an FNV-1a corruption checksum.
Unknown versions/features and malformed/partial records fail closed. Each path is
at most 4096 UTF-8 bytes without control characters; a record is at most 8500 bytes.
Revision overflow refuses an update; no counter reset or wrap is allowed.

Write/sync/reopen/compare a private same-directory temporary record, then publish
an initial selection with a no-replace hard link or replace a validated old record
with atomic rename. Sync the directory before success. An update must retain the
original source identity. Rechecking the old record detects observed preparation
changes; it is not compare-and-swap and does not permit concurrent writers.
Temporary creation has sixteen attempts. Cleanup removes only the attempt's own
name. Process loss may leave orphans which are never resolved or promoted.

`run-selected` validates both recorded images before building and immediately
before launch. It never creates/opens the default volume and has no automatic
fallback. The IDE hard-disk model refuses read-only block nodes, so attach the
candidate with a disposable QEMU overlay and rely on the guest `0x7e` policy to
deny persistent mutations. Native acceptance checks both denial and exact base
image preservation. On Unix the launcher execs QEMU so supervision owns its PID.

## Alternatives and consequences

Keep manual disk-path editing: it avoids a new record format, but does not bind
image identity or exercise interrupted configuration publication. Rewrite the
normal image in place: rejected because a failed conversion could destroy the
only source. Automatically use a surviving temporary/fallback image: rejected
because preparation and published authority would become indistinguishable.

The explicit record adds bounded host allocations, decoding/hashing and sync I/O;
it imposes exclusive offline ownership and retains two image paths. It is not a
kernel allocation, handle, syscall or disk-format change. No latency or physical
power-loss claim is made. Ordinary source/candidate I/O and sync errors precede
publication; failed publication leaves old authority or absence. A post-publication
error reports uncertain acknowledgement; resolve/inspect before retrying. Kill or
host stop may expose only the published old/new record, subject to atomic host
rename/link and meaningful sync. This process-loss model does not qualify physical
controller/cache behavior.

## Security, compatibility and rollback

The host operator, directory and images are trusted. SHA-256 identities and the
record checksum detect modeled changes; neither grants authenticated authority.
There is no new unsafe code, capability grant or guest write permission. Missing,
corrupt, mismatched, stale-image and unsupported records fail before boot; replay
is an explicit offline operator action, not prevented cryptographically.

Old tools/kernels continue using their unchanged GFS2 images; they never interpret
the selection record as disk data. Reverting these tools changes no on-disk GFS2
bytes. Downgrade explicitly selects the retained legacy read-only copy. Data that
will exceed GFS2's limits after a future migration still needs exhaustive reverse
conversion refusal; this selector cannot silently provide that missing behavior.

## Verification

`storage_selection` host regressions cover every truncated/corrupted record byte,
unknown versions/features, differing namespaces, image identity, read-only policy,
revision/name exhaustion, special files, readback corruption, observed authority
changes, ordinary cleanup, eight initial/update publication checkpoints and two
process interruptions at each checkpoint followed by successful reuse.

`tools/test_storage_selection.py` boots initial and updated selections through the
actual CLI, uses comma-containing paths, reads a fresh payload, denies a write,
reads the unchanged payload, verifies all image hashes and refuses a changed source
before boot. It runs in the complete committed-source `cargo xtask test` gate.
[Retained local evidence](../evidence/s23/index.json) identifies the tested commit,
full gate, independent legacy storage corpus and native transcripts. No remote
CI, cross-format import or physical power-cut result is claimed.
