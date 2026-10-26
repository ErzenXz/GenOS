# N1.3/N1.4 retained close-out run

Implementation source: `c8bc2d3e2347c677c3678b784fd1f063861a0db1`.
The [full result](full-result.json) records a clean tree, machine-wide locked
`cargo xtask test`, exit zero and UTC start/finish times. The
[complete transcript](full-test.txt) includes 680 kernel host tests, 106 xtask
tests, the SDK/network checks, all 48 protection probes, normal debug/release
boots, recovery, scripting, pipelines, console modes, power and console workflow.
This is retained local evidence for the declared TCG profile, not remote CI.

The [criterion map](../../../TCP_OWNER_FAIRNESS.md) and
[run index](../index.json) link individual criteria to their witnesses.

- [Host capture index](host-captures.json): all 70 captures from the clean full
  execution, with uncompressed byte counts and SHA-256. Historical captures are
  reused only after byte-for-byte comparison with this run. Six fixed scripts
  and 64 generated seeds retain the complete packet schedules. The generated
  campaign performs 100 rounds per seed and 25,600 stream lifecycles.
- [Native manifest](native-network/manifest.txt),
  [host witnesses](native-network/cross-owner-host.txt),
  [serial](native-network/serial.txt),
  [NIC PCAP](native-network/cross-owner.pcap.gz) and
  [wire analysis](native-network/wire-analysis.json): independently spawned
  Ring 3 child and shell owners, ordered fragmented request and echo, overlapping
  live connections and successful child reap. Manifest records exact tools,
  firmware, image, clean source, command and unchanged timeout budget.
- [Phase archive](full-phases.tar.gz) and [member index](full-phases.json): 1,238
  manifests and logs from this full execution. Member paths are inside the tar
  archive; `.gz` members contain compressed original logs. Index byte counts
  and hashes describe uncompressed originals. Extract into a temporary directory.
- [Starvation negative control](starvation-negative-control.json): both new
  admission-refill regressions fail against the earlier dispatch source. The
  earlier [ingress-guard negative control](../negative-control.txt) is also retained.
- [Additional checks](additional-checks.json) distinguish pre-commit development
  checks from the final clean full execution. Earlier targeted/check records
  name their own source; the full execution repeats all final host regressions.

The SDK-size failure remains in [its result](full-sdk-failed.json) and
[transcript](full-sdk-failed.txt.gz). The implementation fixes it without enlarging
the SDK text page. Earlier incomplete/interrupted full attempts are retained
and classified in [additional checks](additional-checks.json) and the run index;
none is counted as passing. The historical strict kernel-binary Clippy failure
in unchanged `userspace_lifecycle.rs` remains open separately; targeted
kernel-library/xtask Clippy passes. General RFC/active-stream work, physical
hardware qualification and multi-day wall-clock soak are outside N1.3/N1.4's
bounded owner-fairness and scripted-case criteria.
