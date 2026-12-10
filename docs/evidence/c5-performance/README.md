# C5/N1.5 retained local evidence

Release raw samples/spread: [manifest](release/manifest.json), source `1c69ae0`.
Fault raw samples/spread: [summary](network/summary.json), source `d8b173d`.
Both are ARM-hosted x86_64 TCG. The [criterion map and methods](../../PERFORMANCE.md)
define host/guest, callback/full-mask and small-exchange/bulk boundaries.

- `release/sample-001` through `003`: actual QEMU arguments, raw serial bytes,
  host monotonic event observations, checked response samples and native reboot.
- `network/sample-001` through `003`: exact one-image/fresh-data network boots;
  `network/without-http`: separate no-HTTP proof. Whole-campaign CPU is a single
  aggregate, including builds; guest counter spread uses three boots.
- [Budget proposal](proposed-budgets.json): evidence-derived investigation
  triggers for subsequent candidates, not retroactive acceptance thresholds.
- [Driver host tests](host-tests.txt) and [result](host-result.json): nine
  completion/ownership cases on clean `1c69ae0`, refreshing F7.2's changed-source
  references. Six guest perf tests, two report tests, 19 collector tests and 103
  xtask tests passed during development, as did strict measured-target Clippy.
- `rejected-marker-timing`, `rejected-missing-sample`, `rejected-port-busy`,
  `rejected-rebuilt-images`, `rejected-wake-witness`: original raw attempts and
  audit reasons. None supplies accepted performance summaries. The final wake
  failure remains unexplained; the successful unchanged retry is not a fix.

Full committed-source regression: **passed** on clean
`10d6069cfcc4fd2d7dd36f8088493f7595950d79`; [raw output](full-regression.txt)
and [result](full-result.json) retain the exact command and source. This covers
the 19 collector tests, existing host/guest correctness gates, all 188 CPU
mapping-access cases, recovery, scripting, pipelines, console modes, power and
the final console workflow. No timeout, test or resource budget was relaxed.

N1.5's scoped TCG baseline is implemented with retained local evidence. The
complete C5 measurement bullet remains Partial because complete raw
CLI/already-masked/assembly IF-off spans are uninstrumented and candidate budget
qualification has not run. The final evidence-only commit does not alter the
tested implementation.

`index.json` hashes all retained files except itself. Each campaign's original
manifest also hashes its own raw files; temporary original media paths in QEMU
commands identify disposable fixtures reconstructed by the committed harness.
No boot binaries or writable disks are retained here.
