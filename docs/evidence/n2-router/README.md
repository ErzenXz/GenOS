# N2 bounded RA lifecycle evidence

This continuation does **not** close N2.1–N2.4. The
[criterion checklist](../../IPV6.md#n2-acceptance-checklist-and-retained-evidence-map)
maps retained tests to the implemented slice and lists missing software and
native qualification separately. The changes separate address/default-router
leases, process live known-router RA renewals/withdrawal and advertised timers,
preserve independent DAD/local ownership, and retain exact UDP failure ownership.
No new allocation, unsafe code, socket ABI, IPv4 policy or test budget is added.

## Host verification

[Command results and source hashes](host-results.json) identify the tested
uncommitted implementation over `956acde`; the passing full run below identifies
the subsequent clean commit. Raw command output is retained:

| Command | Result | Retained output |
| --- | --- | --- |
| `cargo test -p kernel --lib` | Passed: 683 tests, including 43 IPv6/frame-pump tests | [kernel-host.txt](kernel-host.txt) |
| `cargo test -p genos-shell --lib` | Passed: 63 tests, including DNS parser/transport ownership | [shell-host.txt](shell-host.txt) |
| `cargo fmt --all --check` | Passed | [format.txt](format.txt) |
| `cargo clippy -p kernel --lib -- -D warnings` | Passed | [kernel-clippy.txt](kernel-clippy.txt) |
| `cargo clippy -p kernel --lib --tests -- -D warnings` | Failed: 13 existing diagnostics in unchanged DMA/storage/device files | [kernel-tests-clippy.txt](kernel-tests-clippy.txt) |
| `python3 tools/test_kernel_test_wiring.py` | Failed: existing registry omits three existing network test files | [test-wiring.txt](test-wiring.txt) |

The JSON hashes the unchanged baseline files for both supplemental failures;
their contents match `956acde` byte for byte. They are source/registry failures,
not environmental failures, and are not described as passing checks. No lint
suppression, inventory exclusion, unrelated source edit or skipped test was
introduced. The complete `cargo xtask test` remains the required acceptance run.

## Source-context review and first acceptance attempt

The [first full attempt](full-attempt-1.json) on clean `27c686a` failed the
existing safe-caller-context identity check before other tests;
[its complete output](full-attempt-1.txt) is retained. The seven changed Rust
files (including the new router module) contain no unsafe sites. Review of
their complete changed code and the `NetworkStack` caller confirms all wire
accesses are bounded before indexing/copy, the caller supplies fixed frame
storage under the existing network owner, no references escape, and timers
and output remain allocation-free/bounded. An independent agent review found
the initial no-router DAD and deprecated-echo cases; both were fixed before
the committed host tests above.

The source-context manifest and lexical baseline are refreshed for exactly
those seven files. All lexical sites/digests, semantic review records and other
source identities are unchanged. This required identity refresh does not
weaken the guard or infer any new unsafe-code guarantee. The full gate must
run again on the follow-up clean commit.

## Passing committed full acceptance

`cargo xtask test` **passed (exit 0)** on clean
`6fb86b396a316477990d3d0ab4e36c0b29b87b23` in **2693.745 seconds**. The tree was
clean before and after. [Result](full-result.json) and
[complete output](full-test.txt) retain the command identity and output hash
`ec8290569983fbeb0d889c5de2bd2419c6956969e717c5562e49c7ff06f2da30`.
The [manifest index](full-manifest-index.json) records 277 passed outcomes,
including aggregate records; these are not 277 independent cases. Its original
`build/` paths and hashes do not preserve unrelated raw artifacts by themselves.

The complete unchanged gate passed source-context/guarantee checks, Rust host
and C-boundary checks, storage/serial acceptance, both native network variants,
SDK execution, memory/rollback, all **188 CPU mapping-access cases**, normal
debug/release and recovery boots, failure/transfer/session recovery, all ten
scripting VM cases, both pipeline modes, console modes, all four power cases
and the final console workflow. No assertion, test, fixture profile or timing
budget was weakened or skipped. The first failed source-identity run remains
failed; the supplemental test-target lint and inventory failures above remain
distinct from the passing full gate.

Fresh native dual-stack evidence survives build cleanup:

- Fault-enabled [manifest](network/manifest.txt), [serial](network/serial.txt)
  and [QEMU stderr](network/qemu.txt): passed in 39,679 ms.
- No-HTTP/non-fault [manifest](network-without-http/manifest.txt),
  [serial](network-without-http/serial.txt) and
  [QEMU stderr](network-without-http/qemu.txt): passed in 29,722 ms.

Both identify the same clean source and matching `genos-q35-tcg-v4` environment,
Rust 1.97.0, QEMU 11.1.2 and x86_64 TCG on Darwin ARM. Raw serial hashes match
their manifests and contain the required SLAAC/DAD/router-echo proofs alongside
the existing IPv4/TCP/socket/DNS checks. This reruns native bootstrap control;
it does not turn the new host RA-lifecycle tests into native live-RA proof.
Only documentation/evidence changes follow the tested commit. Regenerable
worktree build output is removed after retaining these records.

The 14 added regressions cover live RA renewal and absent options; every wire
truncation and checksum-valid invalid/duplicate trailing options; MAC changes;
router withdrawal/exhaustion/recovery; independent address/router expiry;
link-local UDP preservation and global UDP failure; preferred-zero deprecation;
two-hour valid-lifetime boundaries; initial no-default-router/deprecated PIOs;
DAD across renewal/router expiry; advertised timer rounding/zero/max values;
single-address capacity/prefix replacement; saturated/infinite deadlines;
exact retired UDP tokens; identity stability across prefixes/reboots; and the
shared-device recovery path with IPv4 disabled and enabled.

These in-memory tests invoke production parsers, `Host`, `NetworkStack` and
the shared frame pump. They do not establish a native application family
matrix, live QEMU RA reconfiguration, RFC-wide conformance or physical-network
qualification. Historical native SLAAC/DAD/router-echo artifacts are linked
from the checklist with their own source/profile identities.
