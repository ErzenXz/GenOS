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
uncommitted implementation over `956acde`; the full acceptance record will
identify its subsequent clean commit. Raw command output is retained:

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
