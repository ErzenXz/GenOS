# F4.1/F4.2 qualified continuation

Clean implementation source: `a112f66bc8bc4f4e25d490771b38acb312d5f69b`.
The unchanged full `cargo xtask test` passed through `~/.genos-codex/fulltest`,
finishing October 27, 2026. The lock wait was 10,234 seconds; `elapsed_seconds`
in the result includes that wait. The complete log ends with all five HVM cases
passing. It also records 742 kernel and 136 xtask host tests, allocation rollback,
all 188 CPU mapping-access cases, normal/release/recovery boots, networking/SDK,
session recovery, scripting/pipelines, console modes, power and console workflow.

The `kernel_tree` and `starting_kernel_tree` hashes match. No kernel runtime
source changed from starting `79916aa`; changes add ownership admission tooling,
records and caller/criterion review. The [criterion map](../../F4_CLOSE_OUT.md)
records the complete handle taxonomy and feature-scoped ownership contracts.
This is local evidence for those stated interfaces, not integration or release
promotion.

`system/` retains text manifests, serial/QMP logs, fixture patches and build output
from this worktree's runs. Per-run source/status distinguishes the final passing
source from earlier interrupted phases. Images, Cargo targets, SDK copies,
packet captures and other binaries are not retained. The old table/retirement and
nested-fault capsules remain on their originally named sources; the current
criterion/caller map records the merged architecture companion evidence too.

`targeted/` contains 13 passing tooling/replay commands on the same clean source.
`compile-fail.txt` records 19 passing documentation tests, including borrow escape.
The nine new ownership tests cover missing/stale/duplicate records, repeated
names, macro definitions/forwarded items, invalid contracts, symlink denial,
capacity and cleanup/reuse. The guard matches 89 lexical declaration occurrences;
macro expansion and semantic field ownership remain review obligations.

`attempts/` preserves both full runs interrupted for further ownership-guard
corrections, never as passes. Their 130 codes are controlling-session interruption
codes; the helper exit was not captured. One intermediate check rejected terminal
return syntax; the follow-up code and regression fix it before qualification.

Verify retained hashes and the full/source, host, owner/rollback and borrow-escape
proof without building or running a VM:

```sh
python3 docs/evidence/f4-qualified/replay.py
python3 docs/evidence/f4-qualified/replay_checks.py
```

Replays check declared artifacts and result contracts; they do not rerun the VM.
The rejection checks mutate only temporary copies and exercise changed bytes,
missing proof and falsified source identity even with its hash updated.
