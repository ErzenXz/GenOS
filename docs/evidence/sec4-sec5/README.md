# SEC4/SEC5 host slice evidence

Implementation and boundaries: [trusted-update contract](../../TRUSTED_UPDATES.md).
Both containing roadmap items remain **Partial**. No guest update, actual
boot-health confirmation or physical power-cut result is claimed.

## Per-root durability: full regression passed

Clean commit `f3c309957147e2b0d9fcab2731773363d240085f` passed
`~/.genos-codex/fulltest` with exit 0 and a clean tree before and after.
The [result](root-crash/first-full/result.json),
[full log](root-crash/first-full/full-suite.txt) and
[280 retained manifests](root-crash/first-full/manifests.json) identify the exact
source and local x86_64 TCG profile. No test, deadline or budget changed.
The supervisor elapsed time uses `time.monotonic`; the wrapper reports lock wait
using `time.time`. Those retained values use different clocks; no execution
duration is derived by subtracting them.

This run passed all **144 xtask tests**, **759 kernel host tests**, all **48
protection groups** across four feature variants each, serial/storage/network,
SDK/allocation rollback, normal/release/recovery boots, recovery transfer,
session recovery, scripting, pipelines, console modes, power and the final HVM
console matrix. These are general regressions; no guest trusted-update flow is
implemented or inferred. The initial [scoped log](root-crash/targeted.txt) and
[source hashes](root-crash/scoped.json) remain retained.

Each root now publishes its clock and required key resets before successor
reads; non-root loader requests cannot introduce uncheckpointed roots.
Actual SIGKILL matrices cover **17 provisioning + 12 root + 69 lifecycle**
boundaries. Tests require signal 9, complete old/new selection, exact stable
release/floor behavior, revoked-key denial, no automatic incomplete-store reset,
reserved scratch cleanup and authorized recovery. Additional regressions cover
intermediate key rotation returning to the original key set, cache root
replacement denial, malformed/oversized/nonsequential successors, clock rollback
and root sequence reservation. The non-root role/time interruption boundary
remains open as specified in the contract.

## Owned verifier-cache follow-up: host gates pass, full regression incomplete

Abruptly killed staging children exposed disposable TUF caches outside fixture
ownership. The follow-up places them in `.prepare-cache-*` directories inside
the locked store. Reopening validates the entire bounded scratch inventory before
any removal, then explicitly unlinks known files and removes cache directories.
Unknown names, symlinks, nested/oversized files and entry exhaustion preserve all
scratch and selected-state bytes for inspection. Scratch never restores trust.

The [scoped log](root-crash/cache-targeted.txt) passes all **148 xtask tests**,
strict Clippy, formatting, Markdown links and both unsafe checks. Its
[source hashes and counts](root-crash/cache-scoped.json) retain **17 additional
SIGKILL cleanup boundaries**, including sequence exhaustion, and **12 partial
cache cases**. Every interrupted stage demonstrably leaves its cache inside the
store, and reopening reclaims it. The total is **115 actual SIGKILL cases**.

Clean commit `2ee6382bdb95c4c9ba664799f605aa281fb2d3f1` ran twice through
`~/.genos-codex/fulltest`, with a clean tree before and after both attempts:

- [First full log](root-crash/cache-full-failed/full-suite.txt),
  [result](root-crash/cache-full-failed/result.json) and
  [manifest/UART index](root-crash/cache-full-failed/manifests.json): all 148
  xtask and 759 kernel host tests pass. Persistence-create and serial-remount
  pass with readiness at 33,144 and 38,860 ms. Serial-input then stops at its
  unchanged **30,000-ms deadline**, before challenge issuance.
- [Unchanged retry log](root-crash/cache-retry-full-failed/full-suite.txt),
  [result](root-crash/cache-retry-full-failed/result.json) and
  [manifest/UART index](root-crash/cache-retry-full-failed/manifests.json): the
  same host gates pass; persistence-create and serial-remount pass at 34,113
  and 31,160 ms. Serial-input again stops before challenge at 30,000 ms.

The [source-scope record](root-crash/scope.json) verifies no guest or existing
harness changes from assigned base `e98ad27`. The follow-up changes only the host
updater and its tests; those paths do not execute in the reference VM. The earlier
`f3c3099` run passed this same serial-input budget at 21,833-ms readiness.
These are unrelated reference-VM readiness timeouts; their exact timing cause is
unproven. The commits are retained under the environmental-failure exception.
**The latest implementation has no complete full-regression pass.** No deadline,
test or budget was altered, and the earlier full pass does not cover the later
cache changes.

The [cleanup record](root-crash/cache-cleanup.json) identifies **90 abandoned
synthetic release-8 caches (221,480 bytes)** removed only after exact five-file
content checks. The first run's regenerable `build/` output was
[removed after evidence retention](root-crash/first-build-cleanup.json).
The failed attempt's build cleanup and the final removal of this worktree's
`target/`, `build/` and isolated task scratch cache are recorded in
[attempt cleanup](root-crash/cache-full-failed/build-cleanup.json) and
[final cleanup](root-crash/final-cleanup.json). No tracked evidence was removed.

## Earlier provisioning/quorum evidence: full regression passed

Clean commit `fba550ef43d90a12be76eb12cef216da9bac5b91` passed
`~/.genos-codex/fulltest` with exit 0 in **3,685.93 seconds**, including the
machine-wide lock (acquired without waiting). The source tree stayed clean.
The [result](provision-quorum/result.json), [full log](provision-quorum/full-suite.txt)
and [manifest index](provision-quorum/manifests.json) retain exact source hashes,
commands and local reference-profile evidence. No test, deadline or budget changed.

The same Rust source passed all **136 xtask host tests**, strict all-target
xtask Clippy, formatting, local Markdown links and both unsafe manifest checks;
the [scoped log](provision-quorum/targeted.txt) retains those commands. The full
run independently repeated host tests, including **700 kernel tests**, all
**48 protection groups** across four feature variants each, normal/release/
recovery boots, serial recovery transfer, session recovery, scripting, pipelines,
console modes, power and the final console workflow.

Added retained regressions cover **17 provisioning interruptions + 1 control**
around directory creation/ownership, initial image/state publication and parent
sync. Thirteen cases have no selected state and require explicit operator
reprovisioning from the original authenticated inputs; five reopen a complete
initial installation. Existing directories are never replaced automatically.
Three additional test entries exercise actual **2-of-3 signature quorums** for
provisioning, every non-root role and both old/new root-rotation authorities,
rejecting insufficient, duplicate and unauthorized signers and checking recovery.
Earlier sequence-reservation, malformed-clock-checkpoint and rotation-cache
corrections are also included in this passing source.

This run uses the pinned dependencies from an existing temporary Cargo cache,
with Cargo offline mode. Guest/kernel/bootloader sources and pre-existing
harnesses are unchanged from the assigned base. These host I/O fault injections
do not establish abrupt-process-stop or power-cut behavior. The remaining trust
and actual guest update/health requirements in the contract still apply.

## Original source and scoped checks

Implementation: `f0f1093a` (full hash in the first result), corrected by
`5f1a2f980141fdddfa33fbab7fdf2628475e1de1`. The latter is the exact clean source
for the retained final targeted checks and two subsequent locked full attempts.
Later corrections are covered by the latest passing source above.

[`second-targeted.txt`](second-targeted.txt) and
[`second-result.json`](second-result.json) retain:

- `cargo test -p xtask`: **124 passed**, zero failed/ignored, with normal parallel
  test execution. Eighteen update test entries include a subprocess helper; the
  parent actually executes that helper with a bare relative store and private cwd.
- Strict xtask Clippy for all targets, workspace formatting, local Markdown links,
  and both unsafe source/review checks: **passed**. The 626 unsafe sites are
  unchanged; the three safe host files refresh the source manifests to 239 files.
- Actual synthetic Ed25519 TUF signatures, both root thresholds, four role expiry
  denials, revoked keys, failed-refresh root/timestamp retention, metadata/time/
  image rollback, malformed nested records, compatibility/length/hash denials,
  directory/root/sequence/image exhaustion, slot reuse, ownership and cleanup.
- Seven lifecycle operations at 19 fault positions: **60 actual injected
  publication interruptions plus 73 successful control cases**. Every case
  reopens an actual filesystem store and checks confirmed-image preservation,
  persistent floors, staging cleanup and authorized recovery.

[`source.json`](source.json) pins implementation source hashes and records that
guest sources and existing harness files remain unchanged from assigned base
`6c172190783ff717a046b7c74fbc457e479d5cac`. Dependencies are host-only; no
pre-existing locked package version was replaced. This does not certify the
dependency graph or establish production key custody.

## Earlier full regression attempts

Every full attempt used `~/.genos-codex/fulltest`; no test, budget, probe or
assertion was removed, skipped or relaxed. The wrapper held its exclusive
machine-wide lock. Dependencies used an isolated temporary Cargo cache because
the sandbox denies host registry writes.

1. **`f0f1093`: failed in new host tests.**
   [`first-full-suite.txt`](first-full-suite.txt) and
   [`first-result.json`](first-result.json) retain seven `update store busy`
   failures during parallel xtask tests. Unrelated concurrent process creation
   could transiently inherit an open lock description until exec. The follow-up
   explicitly unlocks on owner drop, with a duplicated-description regression.
   It also fixes bare-relative provisioning and validates nested cached time/
   roles instead of letting upstream ignore malformed time. These are real
   implementation corrections, not environmental exceptions. The earlier serial
   targeted run is retained as [`first-targeted.txt`](first-targeted.txt); it
   did not expose the parallel lock-lifetime failure.
2. **`5f1a2f9`: host gates passed; serial-input deadline failed.**
   [`second-full-suite.txt`](second-full-suite.txt) retains the original 30,000-ms
   deadline expiring before readiness/challenge issuance. The same image passed
   persistence create at 35,759-ms readiness and remount at 41,285 ms.
   [Manifests and UART](qemu-before-retry/serial-input/manifest.txt) retain the
   failure while guest lifecycle stress still progresses. The assigned base
   already retained [serial deadline failures](../../MERGED_CM_CN_CO_AUDIT.md).
3. **Unchanged `5f1a2f9` retry: host/QEMU gates passed until a host QMP startup failure.**
   [`full-suite.txt`](full-suite.txt) and [`result.json`](result.json) retain exit 1
   after 2,976.13 seconds, including 238 seconds waiting for the lock. All host
   gates passed again, including 700 kernel and 124 xtask tests. Serial input,
   persistence/storage, both network cases, external SDK, memory/process and
   allocation rollback gates passed. Thirty-two complete protection groups
   passed. At `kernel/guard-nmi-upper`, the SMAP-only variant failed with
   `ConnectionRefusedError: [Errno 61] Connection refused` while opening the
   QEMU host QMP socket, before capturing any guest serial log. The same exact
   fixture/image passed base, SMEP-only and both-feature variants.

The final [failed variant](qmp-failure/smap/manifest.json), empty
[QMP transcript](qmp-failure/smap/qmp.json), command, empty QEMU log, fixture patch
and other three variant results are retained under `qmp-failure/`.
[`protection-summary.json`](protection-summary.json) records reached groups.
The unchanged harness checks whether the QMP socket path exists before connecting;
connection refusal at that host boundary is an emulator/host startup failure,
not an observed guest guard-page failure. Its exact scheduling cause is unproven.
The commits are retained under the task's environmental-failure exception.

**The earlier `5f1a2f9` full regression remained red.** Later protection groups,
normal/recovery boots and the console acceptance tail were not reached in that
attempt. Passing host results and partial QEMU progress did not compose an
uninterrupted full pass. The later `fba550e` full pass retained above supersedes
that result for its exact source. No guest update integration or containing
SEC4/SEC5 gate closure is inferred.

## Capsule verification and cleanup

`index.json` lists byte counts and SHA-256 digests for every retained record;
`verify.py` checks those identities using Python's standard library. Generated
images, source archives, SDK copies, Cargo output and temporary registry cache
are regenerable and are removed after evidence retention. `cleanup.json`
records the exact removed directories and sizes; tracked evidence stays here.
