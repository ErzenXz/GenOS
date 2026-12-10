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

### Retention correction and complete console-byte replay

The initial collector selected UTF-8 files by suffix, with a 2 MiB file cap.
It omitted seven small `.conf`/`.sha256` files and the final console workflow's
two `serial.bin` byte streams before regenerable output was removed. The original
full-suite result is valid, but that console record is **not a self-contained
raw archive**. Its absent streams are listed explicitly in the
[supplemental audit](console-byte-replay-audit.json); they were not reconstructed
or relabeled as a different run.

The [seven auxiliary files](reconstructed-auxiliary.json) were reconstructed
from the recorded backup hash fields or exact fixture constants at `beda05f`.
Every reconstructed byte sequence matches its original manifest SHA-256; the
provenance is recorded separately from original raw captures.

`cargo xtask test-console-workflow` then passed on clean `7a2fde2` in 67.049
seconds with all implementation files unchanged from `beda05f`. Its complete
[manifest](console-byte-replay/manifest.json),
[runner result](console-byte-replay/runner-result.json), command/progress/QEMU
records and both raw serial streams are retained. The `.bin` streams use
lossless `zlib-base64` JSON records with decoded byte length and SHA-256, avoiding
a suffix-based omission. The [audit](console-byte-replay-audit.json) verifies all
eight manifest-listed files, including decoded stream bytes. Decode and check:

```sh
python3 - <<'PY'
from pathlib import Path
import base64, hashlib, json, zlib
for path in Path('docs/evidence/f7.2/console-byte-replay').glob('*/serial.bin.json'):
    entry = json.loads(path.read_text())
    raw = zlib.decompress(base64.b64decode(entry['zlib_base64'], validate=True))
    assert len(raw) == entry['bytes']
    assert hashlib.sha256(raw).hexdigest() == entry['sha256']
    print(path, len(raw), entry['sha256'])
PY
```

This is a fresh console run, not a replacement identity for the full run. No
existing acceptance check or deadline changed. Regenerated output was removed
again after this retention; [cleanup](cleanup.json) records both passes.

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
the remaining exhaustive historical-counterexample and guarantee-boundary review.
The separate F4.4 per-site review retains its own status. The October 27 checked
counterexample index in `F72_GUARANTEES.json` pins the three old-source failures,
including their failing outcomes and fixture/observation bytes; it never promotes
them into successful host proofs.
