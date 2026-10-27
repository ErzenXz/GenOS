# F7.2 October 27 continuation

This is a bounded audit/checker slice, not F7.2 closure. The 32-family map now
exposes protection and boot-policy boundaries explicitly. Four boot host modes
have proofs; five protection modes and actual boot restoration/VM review remain open. Twelve previously
omitted observations are reviewed in [F72_REVIEW.md](../../F72_REVIEW.md), with
original raw absence distinguished from mutation controls and current regressions.

[Fresh host result](host-result.json) and [output](host-tests.txt) ran on clean
`b2604241fcea6fa33abd6aa61fddfd07633c77fb`: ABI, bootloader, kernel (759), shell
(63) and xtask (137) tests passed. The 145 mapped proofs all resolve exactly once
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

## Fresh framebuffer counterexample

The [edition-2021 result](framebuffer/result.json), [fixture](framebuffer/fixture.rs)
and [independent hash/blob audit](framebuffer/independent-audit.json) retain the
same host test on exact archived production ABI, geometry, theme and framebuffer
sources. Old `c121a59` exits 101 because pixel `(0,1)` is missing; fixed `33810c0`
and current `709fe09` each exit zero. Padding/tail canaries are checked first.
The only source modification is the appended test suffix, checked byte-for-byte;
no mocks or production substitutions are used. Commands and complete source/log
hashes are retained with portable wrappers. Compiler outputs were removed.
This is a fresh host-RAM reproduction, not the missing original oracle transcript
or a hardware/MMIO result. The [first edition-2024 attempt](framebuffer/superseded-edition-2024/result.json)
remains separate; the accepted fresh replay matches the archived workspace edition.
The three original checked counterexamples retain their separate gate index;
this additional capsule has a retained independent blob/hash audit.

## Required full-suite attempt: blocked by shared runner

[Record](full-blocked.json) and [raw output](full-blocked.txt) preserve the attempt
on clean `709fe09f029a3fbcacbd6cccd31e5fa2a20fe964`. It waited at least 165.2
minutes without acquiring the machine-wide lock. Several other worktree runners
remained present; no cause of their lack of progress was established. Only this
worktree's queued session was interrupted, using its job-control interface;
`cargo xtask test` never started. No lock, other process, test or budget changed.
The supervising session exited 130. This is an environment-blocked attempt,
not a completed full regression or a production failure. Commits are retained
under the environment-only exception; a fresh locked full run remains open.

[Final local checks](local-checks.json) retain exact results and source/map hashes;
strict completion deliberately refuses the still-open criteria.
[Cleanup](cleanup.json) records deletion of this worktree's target and all
temporary Cargo/replay directories after the queued session ended. Logical size
is recorded separately from physical free-space change because the cache used APFS clones.

The initial final-check collection invoked the link checker before creating its
linked result JSON. That ordering failure and the corrected link-check retry
remain in the local-check output and command record; no production test changed.

The retained Rust test outputs preserve their original trailing blank lines.
`git diff --check` reports six new-blank-line-at-EOF notices for those raw logs;
they are retained byte-for-byte so their recorded hashes remain valid.
