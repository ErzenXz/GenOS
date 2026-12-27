# December 27 guest boots

Host suites and guest runs for clean `06c1203c971bf62a4643355760db70081baed49c`, the merged December 27 branch plus
the fixes its first boots required. The host is macOS arm64 with Rust 1.97.0.

**This is not the reference environment.** The runs use Homebrew QEMU 11.2.0
under TCG, with firmware SHA-256
`3c50ff1f61152d1d859c091714b2eb491fcaba53aefdb6449714de12cc31dfae`. The
`genos-q35-tcg-v4` profile pins QEMU 11.1.2 and different firmware, so nothing
here qualifies a roadmap gate that names that profile.

- [`result.json`](result.json) and [`host-tests.txt`](host-tests.txt): five locked
  host suites, 1,174 passed, 0 failed.
- [`guest-results.tsv`](guest-results.tsv): exit code, duration and log SHA-256 of
  each guest command. `prot-` rows are `tools/test_exception_entry.py` cases run
  with `--feature-profile all`; `fault-` rows are `tools/test_fault_containment.py`
  cases. The host slept during the run, so long durations are not performance data.
- [`initial-rip-serial.txt`](initial-rip-serial.txt) and
  [`nmi-iret-serial.txt`](nmi-iret-serial.txt): guest output of the two failed
  cases. Other raw guest logs were not retained.

The queued cases ran on `56c023b8`, whose guest sources are identical.

The refused, failed and unrun checks are listed in
[VERIFICATION.md](../../VERIFICATION.md#december-27-guest-boots).
