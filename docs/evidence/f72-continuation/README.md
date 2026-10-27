# F7.2 October 27 continuation

This is a bounded audit/checker slice, not F7.2 closure. The 32-family map now
exposes protection and boot-policy boundary modes as open. Twelve previously
omitted observations are reviewed in [F72_REVIEW.md](../../F72_REVIEW.md), with
original raw absence distinguished from mutation controls and current regressions.

[Fresh host result](host-result.json) and [output](host-tests.txt) ran on clean
`b2604241fcea6fa33abd6aa61fddfd07633c77fb`: ABI, bootloader, kernel (759), shell
(63) and xtask (137) tests passed. The 143 mapped proofs all resolve exactly once
in that output. The map compares 319 workspace inputs to that revision, including
production dependencies and included corpus/configuration/transcript files.
The source set is conservative; it is not an attestation of arbitrary external
build dependencies, environment variables or the semantic meaning of a Rust test.

The [first attempt](host-initial-failed.json) and [output](host-initial-failed.txt)
remain failed: the four initial package suites passed, then xtask could not cache
a missing `defmt-macros` crate in the sandbox's read-only shared Cargo home.
The successful retry used a temporary APFS clone of the Cargo registry, allowing
small missing dependency downloads there without mutating the shared cache.
No test or budget changed.

The checker has 24 negative/success/exhaustion/cleanup tests. They exercise missing
families/modes, production dependency drift (including embedded binary input),
path selection, failed-run relabeling, wrong source/outcome, absent or changed
fixtures/observations, generic build errors, incomplete cycle order, manifest
inventory mismatch, budget exhaustion and read-only refusal/retry.
The three old-source counterexamples remain under the [original capsule](../f7.2/README.md).
The checked index pins their failing results, exact old source blobs, fixtures,
serial/QMP records and specific failure signatures. It does not count a generic
failed invocation as reproduction or promote a failure into a successful proof.
