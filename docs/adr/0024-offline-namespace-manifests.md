# ADR-0024: Retain bounded offline namespace comparison manifests

- **Status:** Proposed; implemented host slice, pending integration review.
- **Date:** 2026-10-20
- **Decision owners:** storage/build-tool maintainers
- **Related roadmap:** S2.3
- **Supersedes:** None; ADR-0008 still owns future provider/import requirements.

## Decision

Introduce `manifest-data`, `verify-data-manifest` and `check-gfs2-downgrade` as
explicit offline host operations. ADR-0008 requires a retained complete manifest
for migration, while the legacy selector compares decoded namespaces only in
memory. Store a bounded versioned path/kind/order/length/SHA-256 artifact now,
using the independent GFS2 host decoder, and make the legacy representability
preflight executable without claiming a new provider exists.

The [storage contract](../STORAGE.md#offline-namespace-manifest-and-downgrade-preflight-october-20)
defines canonical envelope grammar, namespace/data budgets and all failure paths.
GFS2 has no persisted owner/mode/timestamp metadata; explicitly encode its absence
and refuse unknown metadata profiles rather than inventing or dropping fields.
Preserve entry order and spelling under the existing case-insensitive ASCII policy.
A future provider must supply an independent decoder and deliberate metadata
version before using these artifacts for its conversion/activation gate.

Reuse the existing tested offline publication protocol with a format-specific
readback validator. No-replace publication preserves another owner's name and
never modifies the image. The source/directory must stay exclusively offline.
Interrupted preparation never becomes authority; a post-publication error reports
uncertain acknowledgement. SHA-256 file identities and an envelope corruption
checksum are comparison mechanisms, not authentication or selection authority.

The manifest envelope permits the proposed growth comparison budgets, while the
exporter still accepts only current GFS2 images. Preflight reports every valid
entry beyond legacy path/file/entry bounds. Unsupported kinds, policies and
metadata fail parsing. Passing preflight is not proof of reverse conversion.
Neither preflight nor verification writes disk content or changes selected images.

## Alternatives and consequences

Keep only ephemeral comparisons: cannot retain the exact namespace comparison
input. Extract a host tree: host case/permissions/timestamps would introduce
another policy and could lose directory order. Embed raw payloads: duplicates
backups and confuses comparison with import. A small canonical text artifact
separates those responsibilities while remaining independently reproducible.

No dependency, unsafe code, syscall, guest quota, permission or disk format changes.
Python's standard-library SHA-256, already a required host tool, hashes bounded
legacy file bytes over stdin; subprocesses are reaped on ordinary errors. The
comparison implementation and regression suite exceed the roughly 500-line
reviewability signal because they include a strict standalone parser, real CLI
fixture, every-byte parser rejection and every publication checkpoint, rather
than sharing a parser with an unimplemented target provider.

## Compatibility, rollback and evidence

Old kernels/tools continue reading unchanged GFS2 images. Removing these commands
leaves optional manifest text for inspection. No in-place migration is introduced,
and manifest files never activate automatically. Unknown versions fail closed;
a future profile must not reinterpret `metadata=absent` as asserted ownership.

`storage_manifest` host tests retain parsing, quota, complete comparison,
exhaustive bounds-refusal, ordinary cleanup and 16 process-cut cases.
`tools/test_storage_manifest.py` independently serializes expected namespace bytes
and exercises real CLI success/refusal behavior in `cargo xtask test`.
The [S2.3 checklist](../STORAGE.md#s23-acceptance-checklist) keeps richer metadata,
new-provider import/activation, actual downgrade and physical cuts open.
