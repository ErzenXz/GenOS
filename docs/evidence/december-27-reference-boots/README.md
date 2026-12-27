# December 27 reference boots

Guest runs on the pinned reference environment: QEMU 11.1.2 under TCG, the
pinned firmware and `genos-q35-tcg-v4`. The host is macOS arm64 with Rust 1.97.0.
The final source is clean `58b604d6d3a03ce605f76eccdba40fcee9aa261a`.

- [`guest-results.tsv`](guest-results.tsv): every run in order, failures included,
  with its commit, exit code, duration and log SHA-256. `not-retained` means a
  later run of the same command overwrote that log.
- [`result.json`](result.json) and [`host-tests.txt`](host-tests.txt): five locked
  host suites on `58b604d6`, 1,176 passed, 0 failed.
- `pipelines/`: manifests, outputs and serial transcripts of the three pipeline
  boots on `58b604d6`. Manifest hashes also name fixture and decoded-file dumps
  that were not retained. `serial.txt` is the manifest's `serial.log`.
- `console-modes/`: manifest and transcript of the console mode boot.
- `perf/`: the failed run that exposed the TCP defect, the run refused by the old
  budget file (manifest only), and the passing three-sample run.

Several checks ran at once on this host, so durations in the table are not
performance data. The timing runs had the machine's guests to themselves.

`test-protections` and `release_protection.py` ran on `f1f93a6e` only. The later
commits change the shell, test harnesses and TCP receive path, not page tables,
exception entry or CPU setup, but that is a reading of the diff, not a rerun.

The defects found are described in
[VERIFICATION.md](../../VERIFICATION.md#december-27-reference-boots).
