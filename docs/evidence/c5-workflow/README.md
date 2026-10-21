# C5 workflow close-out evidence

The accepted implementation source is clean commit
`852c7f153379d290e43a44c29202db572a5e7697`. `full-test.txt` is the complete
`cargo xtask test` output and `full-test-result.json` records its zero exit,
commit/tree and log hash. The final documentation/evidence commit follows that
tested implementation; it makes no kernel, runtime or harness changes.

The [acceptance checklist](../../CONSOLE_WORKFLOW.md#acceptance-checklist-and-evidence-map)
connects every scoped criterion to raw evidence. This closes two C5 bullets,
not all of C5, R3 or independent release qualification.

| Files | Meaning |
| --- | --- |
| `full-workflow/` | Final full-suite combined workflow, eight-child concurrency, guest reboot and additional fresh-VM readback. Manifest contains independently decoded complete NOTE/COPY bytes and disk hashes. |
| `full-quota-validation/` | Native kernel quota/authority/full-table probe and clean-source manifest. |
| `full-network/` | Passing final network validation with privilege-stack watermark. |
| `full-suite-manifests/`, `full-suite-index.json` | All 280 source-matched passed manifests, including parent/profile records and 188 mapping-access runs. These are records within one full-suite run, not 280 independent acceptance runs. |
| `shell-layout.json` | Current shell ELF load-segment sizes and binary hashes; two unique linked images, with validation emitted under two feature artifact names. Binaries are regenerable and not retained. |
| `targeted/`, `targeted-command-5.txt` | Earlier passing standalone workflow on clean `388851e`, before the later image/stack adjustments. |
| `process-handles*`, `normal-host*` | Source-pinned targeted host test output/results used by the guarantee ledger; final full suite repeats host coverage. |
| `focused-normal/`, `focused-normal-*` | Passing debug/release normal transcripts after replacing the old three-job assumption with eight-job exhaustion and cleanup. |
| `focused-network-*` | Focused passing network rerun and its preceding attempt, without changing the deadline. |
| `failed-workflow-{1,2,3}/`, `targeted-command-{1,2,3,4}.txt` | Earlier workflow protocol/deadline, frame-map and ordering failures. Records remain unchanged; a later pass does not erase them. |
| `failed-network-stack/`, `failed-network-deadline/` | Earlier unchanged stack-headroom failure and progressing no-HTTP 30-second deadline failure. Final no-HTTP completion is 29,600 ms, with a narrow observed margin. |
| `failed-normal-capacity/` | Old normal-console transcript rejected the fourth job despite the new eight-child backing; fixed by filling/rejecting/cleaning the full eight-job table. |
| `full-attempt-{1,2,3,4}*` | Earlier full-suite failures: stale source-pinned guarantee evidence, validation shell image overflow, privilege stack headroom, then old normal-console capacity expectation. |
| `final-checks.txt` | Final formatting, strict xtask Clippy, documentation/unsafe/guarantee checks and roadmap audit output. |

Raw UART/QMP/build `.bin` and `.log` files were copied byte-for-byte to `.txt`
so they remain visible as tracked evidence. They were not decoded, stripped,
normalized or edited. Raw UART/QMP captures preserve firmware CRLF and the
console prompt's trailing space, so the default Git whitespace check reports
those bytes. Source/document/metadata whitespace checks exclude only these four
raw full-workflow UART/QMP captures; no executable test or budget is changed.
`artifact-origins.json` maps copies captured by the archive
script to original paths and hashes. Some earlier manually copied records have
only their source/result record and the complete `SHA256SUMS.json` index.
Original manifests deliberately retain their original filenames and hashes:
for example `write/serial.bin` corresponds to archived `write/serial.txt`.
QEMU/QMP logs and commands are retained alongside the serial stream. Image and
firmware hashes remain in manifests; disk images and executable binaries are not
stored in Git. `build/` and Cargo `target/` are regenerable and removed after the
final full run. `SHA256SUMS.json` indexes every retained file except itself.

No deadline, image size, stack, serial or settling budget was increased. The
workflow still uses 120 seconds per supervised VM and a 1 MiB serial budget.
The eight held init applications are real Ring 3 processes; this is a concurrency
floor with exact cleanup, not mixed busy-app, soak, physical-power-loss, physical
hardware, KVM or independent clean-environment evidence.
