# F7.2 retained review evidence

The [old-source result](baseline-result.json), [exact appended fixture](baseline-fixture.rs)
and [failed output](baseline-ramfs.txt) reproduce malformed-archive prefix
publication on clean starting source `c5d821b05541cec548eb4e4e5727efd345f22ca0`.
Only a host test module is appended to the byte-identical old production parser.
The expected failure is retained as **failure**, not counted as a passing negative
test. The temporary Rust binary/source directory was removed afterward.

## Clean committed-source acceptance

[Result](result.json) and [full output](full-suite.txt) retain `cargo xtask test`
on clean `beda05fd875c93bdc92f69645a33645fe925f37a`: exit zero in 2,471.137 seconds,
with a clean source tree afterward. All 631 kernel tests, 15 new evidence-gate
tests, the growth-provider/ABI/loader/shell/xtask host suites, 188 actual CPU
mapping cases, SDK, normal debug/release, recovery/session, scripting, pipelines,
console modes, power and final console workflow passed. Seven new production
RamFs tests cover the fixed parser. Existing deadlines/budgets were unchanged.

The [artifact origins](artifact-origins.json) map 1,320 retained text records to
their original build paths, including manifests, serial/QEMU/QMP, commands and
fixtures. Regenerable images, source archives, SDK targets and disposable disks
are not retained; their identities remain in manifests. Source archives replay
through the recorded Git revisions. [F5 archive replay](f5-replay.txt) additionally
validated all 35 previously retained IRQ proofs. The final file hash index covers
the capsule. This evidence-only follow-up changes no runtime or test implementation.

## Fresh historical counterexamples

The [commands and outcomes](replay-commands/commands.json) retain every attempt.
These are fresh runs of old production source, not recovery of the original
historical artifacts. The archived v3 execution settings match the current VM
arguments, but their QEMU version pin was 11.1.1. Actual execution here uses
11.1.2 on ARM TCG; environment identities, exact commands, image/archive hashes
and fixture patches remain explicit. No v3 reference qualification is claimed.

| Run | Exact source and result |
| --- | --- |
| [Fixed historical clock](system/tick-clock-evidence/1792548598755083000/manifest.json) | `0530eef` passed `before=3 first=4 final=6`, three IRQs and all transition flags. It was initially selected as a failing ref; source inspection showed it already contained the fix. The passing outcome remains passing. |
| [Pre-fix clock](system/tick-clock-evidence/1792548704839359000/manifest.json) | `be6b221` fails the existing ordinary validator with `before=3 first=1 final=3 monotonic=0`; QMP observes the deliberately halted guest still running. This is the reproduced regression, not an accepted clock run. |
| [Initial lifecycle observation attempt](system/f72-historical-lifecycle/1792548717611494000/manifest.json) | Exact `19f53ad` plus its original fixture template reaches 231 complete cycles and panics during 232 at `userspace.rs:6503`. The one-off observation check fails because it expected panic-message text that this older kernel never prints. Status remains `failed-reproduction`. |
| [Corrected lifecycle observation](system/f72-historical-lifecycle/1792548795989794000/manifest.json) | A fresh execution of the same old source/template again reaches the exact cycle-232 panic. The observer checks every ordered begin/completion, original source statement, exact panic location, absence of final completion and live QMP. Status is `reproduced-failure`, never a passing lifecycle qualification. |

The [retained lifecycle observer](historical-lifecycle-runner.txt) extracts the
original fixture literal with Python AST rather than executing archived Python.
It appends that fixture and inserts its call; existing production code remains
unchanged. The old arithmetic is `PING_COUNT.fetch_add(1, Ordering::AcqRel) + 1`
at the asserted original source line. No existing test, CPU validator or budget
was relaxed to observe these counterexamples.

The [criteria](../../F72_REVIEW.md) distinguish this bounded implementation from
the remaining exhaustive historical-counterexample and every-site unsafe review.
