# Serial recovery and C4 acceptance evidence (partial)

When the terminal shell has terminated and its three replacement attempts are
exhausted, or replacement allocation fails, the serial terminal emits
`RECOVERY_CONSOLE_READY` and offers `recovery> `. The production fallback uses
a fresh kernel-owned parser, decoder and line buffer. It requires neither the
Ring 3 shell nor graphics nor a configuration file. This does not recover from
a kernel fault or from boot rejection before the runtime terminal exists.

The handoff is irreversible for this boot. Runtime/service dispatch stops.
Initially the console inspects the **mounted RAM view**. An explicit
`mount readonly` performs bounded media reads through the storage owner; no
recovery command writes, flushes or changes the disk's mount flag. Following a failed
commit, files retain the last acknowledged snapshot while media can contain a
newer unacknowledged snapshot. `status` preserves that distinction through the
existing `/STORAGE.STATUS` contents. See [storage outcomes](STORAGE.md#commit-and-recovery).

| Command | Result |
| --- | --- |
| `help` | Commands and view limitation |
| `status` | `view=mounted-ram access=readonly` initially, or `view=media-snapshot access=readonly` after successful remount, then storage status |
| `mount readonly` | Validate and install the newest complete media snapshot of `/USER`; retain session/initrd nodes; never create, repair or flush media |
| `ls` | Every mounted node except root, including nested paths, kind and byte count |
| `cat /PATH` | File text, LF-separated and wrapped at 80 bytes; control/extended bytes become `?` |
| `export /PATH` | Exact file bytes encoded as lowercase hex |

Paths are absolute, at most 64 bytes, with the existing case-insensitive VFS
lookup. There is no quoting, relative traversal, wildcard or variable expansion.
Missing files and directories return `recovery file unavailable`. All commands
that could mutate state, restart programs or control power are rejected,
including `repair`, `restore`, `mount rw`, `shutdown` and `reboot`. The legacy framebuffer
diagnostic parser is separate and is not reachable through this serial surface.

Input admits 80 printable ASCII bytes. Backspace edits the last byte. An
overlong line is discarded through Enter or Control+C, even if Backspace follows
the overflow; a valid truncated prefix is never executed. Control+C and an
expired escape prefix clear the entire pending line. The bounded serial-key
decoder drops unknown escape sequences and flattens bracketed-paste newlines;
paste exhaustion discards the remainder through its closing delimiter. No
history or completion is offered. CRLF submits only once. Each polling iteration
consumes at most 16 UART bytes. Read/list/export work is bounded by the existing
32-node, 512-byte-file namespace and uses no process handles or heap allocation.

An export looks like this:

```text
recovery> export /USER/NOTE.TXT
RECOVERY_EXPORT_BEGIN bytes=3
hex=4100ff
RECOVERY_EXPORT_END
recovery>
```

Capture the serial output, concatenate only the `hex=` payload lines between
these markers, and decode pairs of hex digits. Require the end marker and exactly
the advertised byte count before accepting the capture. Empty files have zero
payload lines; each other line encodes up to 32 bytes. A dropped connection or
host stop can leave an incomplete capture. Discard it and repeat the command
while the current view is still available. This is file export, without volume
metadata, a checksum or an acknowledgement of durable backup publication.

For a whole-image backup, restore or conservative repair, stop the VM and use
the existing [offline storage commands](STORAGE.md#offline-gfs2-backupexport-and-read-only-restore-s23).
Keep the original image. `restore-data` publishes a separate read-only image;
it does not activate it. Host controls remain [host stops](TERMINAL.md), without
guest shutdown or flush semantics. Selecting a recovered image requires a new
boot for an offline restore. Guest whole-volume backup/restore, authorized repair,
service restart and ordered shutdown remain open C4 work.

## Read-only media remount

`mount readonly` permanently seals persistent write authority before any I/O and
silently discards cache entries, including dirty entries left by an uncertain
commit. It scans the existing partition and both 40-sector GFS2 slots, selects
the highest valid generation, rereads and validates the selected slot, and builds
a private candidate namespace. Only a complete candidate with a storage-status
node replaces `/USER`. Session/initrd nodes remain; stale persistent RAM files
do not. The static candidate is cleared on success and failure. The command
allocates no process frames or handles and does not resume runtime dispatch.

Success prints `RECOVERY_MOUNT_READONLY_OK generation=N`. `status` then reports
`view=media-snapshot`, `state=readonly` and `view=recovered-media`. Recovered files
can include a complete mutation whose caller saw failure. Reading them grants
no new durability acknowledgement. A subsequent failed remount retains this
previously recovered view and its label.

An absent controller/partition, invalid or blank snapshots, I/O failure or
namespace exhaustion prints a specific failure followed by `prior view retained`.
It leaves all prior RAM files and `/STORAGE.STATUS` unchanged. Persistent writes
remain denied even on failure. Any unreadable slot aborts this conservative
command; corruption in a readable slot permits selection of the other valid
slot. It neither repairs a slot nor creates a blank volume. Repeated commands
start with an empty cache and candidate. There is no writable-remount command.

## Acceptance checklist

Each row decomposes a criterion in the four C4 roadmap bullets. Checked rows
have implementation and local evidence within the scope stated here. An open
row names missing implementation/evidence, not an external blocker. C4 is
**Partial**, not closed; no physical hardware, independent reviewer or long-run
dependency prevents implementing its remaining guest behavior here.

| Criterion | Status and retained evidence |
| --- | --- |
| [x] Guest exit, including malformed statuses | `userspace/shell/src/parser.rs` exit tests; existing process-exit syscall; normal transcript in `tools/xtask/src/normal_boot.rs` exercises nonzero exit with live child. |
| [x] Shell/session restart and cleanup | `kernel/src/session.rs` finite budget; `kernel/src/userspace.rs` exact-instance cleanup/restart validation; normal transcript checks fresh commands/jobs and exact frame baseline. Session fault fixture checks actual UD2 replacement and frame equality. |
| [ ] Guest shutdown | No active serial/native shutdown interface or ordered power-off implementation. Legacy framebuffer power-port writes do not qualify. |
| [ ] Guest reboot | No active serial/native reboot interface or bounded reboot outcome. Legacy reboot loop does not qualify. |
| [ ] Power privilege checks | No power capability/request exists; exit only affects the caller. Recovery rejects power commands. |
| [ ] Bounded service stopping | Optional-service supervision is a host-tested backend model (`kernel/src/supervision.rs`), without runtime integration or a global stop protocol. |
| [ ] Storage draining for power operations | Mutations commit synchronously, but no power drain/quiescence path exists. A read-only remount performs no flush. |
| [ ] Explicit failure outcomes for complete lifecycle/power path | Exit/restart exhaustion/allocation failure and remount failures are explicit; device-stop/drain/power failures remain unimplemented. |
| [x] Functional serial parser independent of shell/graphics | `kernel/src/recovery_console.rs`; host parser cancellation/overflow/paste tests; `cargo xtask test-recovery` and session fixtures enter the production fallback. |
| [x] Inspection | Host tests for full namespace/text/binary boundaries; ordered QEMU `status`, `ls`, `cat` responses. |
| [x] Read-only media mount | `PersistentFs::remount_read_only`; production `BlockIo` host fault tests; ordered QEMU remount, status and exact export in `test-recovery`. |
| [x] File export | Exact bounded hex encoding in parser host tests (empty through 512 bytes) and QEMU transcripts before/after remount. Whole-volume export is not claimed. |
| [ ] Guest backup | Serial file export has no volume metadata or durable publication acknowledgement. Existing offline `backup-data` evidence in [STORAGE.md](STORAGE.md#offline-gfs2-backupexport-and-read-only-restore-s23) does not implement guest backup. |
| [ ] Guest restore | Only offline `restore-data` publication into a separate read-only image exists; no serial guest restore. |
| [ ] Authorized guest repair | Offline conservative `repair-data` exists; no guest authorization protocol or repair command. |
| [x] Failed shell returns to usable state | Normal nonzero exit/restart; session fixture executes four actual Ring 3 UD2 faults, checks a usable replacement after the first and inspection after finite exhaustion. |
| [x] Replacement exhaustion/allocation failure returns to usable state | Budget host tests and QEMU exhaustion; allocation fixture enables the existing real frame-allocation seam at replacement, then reads/exports session data in recovery. |
| [ ] Failed optional service returns to usable state | Backend-model cleanup tests exist; no real optional-service runtime failure fixture. |
| [ ] Damaged configuration returns to usable state | Fallback requires no config; no guest startup/configuration execution or damaged-config integration fixture. |
| [x] Unavailable device returns to usable inspection | Session fixtures boot without storage/NIC, reject remount as unavailable, then inspect/export `/TMP` and answer a fresh nonce command. This covers absent-device behavior, not hot removal/timeouts. |
| [ ] Failed flush returns to usable documented state | Production commit/quarantine host tests in `kernel/src/storage_tests.rs` cover final-flush failure and failed acknowledgements. No failed-flush-to-serial-recovery fixture. |
| [ ] Interrupted recovery returns to usable state | Parser cancellation and all read-sector failures preserve usable RAM; offline transfer has process-interruption tests. Interruption during guest restore/repair remains unimplemented and untested. |
| [x] Host controls distinguished from guest shutdown | [TERMINAL.md](TERMINAL.md) explicitly distinguishes host stops and QMP guest-shutdown events; recovery rejects shutdown/reboot. |

## Local verification

- `cargo test -p kernel --lib recovery_console`: parser admission, exact binary
  export, full namespace, cancellation, overflow/paste exhaustion, immutable
  inspection and remount-request/view-label separation.
- `cargo test -p kernel --lib storage_under_test`: real production storage state
  machine, including remount with every failed scan/reread sector, corrupt/blank
  media, absent partition, capacity exhaustion/retry, dirty quarantined cache,
  repeated calls and maximum generation. No write or flush is allowed by those
  remount fixtures; previous namespace and cleared scratch are asserted.
- `cargo test -p xtask recovery_boot`: ordered remount proof and every omitted,
  duplicate or substituted reply, malformed/overflowed generation.
- `cargo xtask test-recovery`: normal shell acceptance and restart exhaustion,
  RAM inspection/export, rejected writable mount, real read-only remount, media
  status/export, mutation denial, overflow/cancellation and usable final help.
- `cargo xtask test-session-recovery`: negative Python harness tests, then two
  disposable normal-image fixtures from clean committed source. `cpu-fault`
  injects only a shell UD2 command; `allocation-failure` enables the existing
  allocator seam and fails the first replacement allocation. Both use absent
  optional storage/NICs and require usable recovery after failed remount.

The full `cargo xtask test` includes both QEMU recovery gates. Manifests under
`build/normal-evidence/*/recovery/` retain normal image/source identities,
environment, ordered serial logs and outcomes. Session manifests under
`build/session-recovery-evidence/*/{cpu-fault,allocation-failure}/` additionally
retain source archive/fixture hashes, patches, build logs, QEMU commands, image
hashes, resource baseline and serial hashes. Disposable fixture build trees are
removed automatically. These are reference-VM local results, not remote CI or
hardware qualification.

### October 19 retained close-out slice

Full `cargo xtask test` passed (exit 0) on clean
`ec33eac5d8db16f62a8e966aa408f33fb8ce39d0`: 613 host Rust tests (24 ABI,
484 kernel, 37 shell, 68 xtask), 16 protection-harness and 10 session-harness
regressions, all storage/network/SDK/memory phases, all 52 exact-address CPU
protection probes across four feature profiles, normal debug/release acceptance,
serial recovery and both new session fixtures. Normal/validation manifests match
`genos-q35-tcg-v4`, Rust 1.97.0, QEMU 11.1.2 and the pinned firmware. Strict
Clippy passed for kernel library/tests, normal and validation kernel binaries,
and xtask; formatting and Markdown links also passed.

| Result | Exact retained artifact |
| --- | --- |
| Complete suite | `build/c4-closeout-full-test.log` |
| Source/profile/hash index, including earlier failures | `build/c4-closeout-evidence-index.json` |
| Normal debug acceptance | `build/normal-evidence/1792416654241263000/normal-debug/` |
| Normal release acceptance | `build/normal-evidence/1792416734067650000/release/` |
| Exhaustion, real media remount/status/export | `build/normal-evidence/1792416796426553000/recovery/` |
| Real UD2 faults, usable first replacement, exact first-replacement frame baseline, exhaustion and usable inspection | `build/session-recovery-evidence/1792416855993560000/cpu-fault/` |
| Actual replacement frame allocation failure, unavailable mount and usable inspection/export | `build/session-recovery-evidence/1792416855993560000/allocation-failure/` |

The index SHA-256 is
`db8edaab50809cd46de37762e54af76f99388f246a2d3322401371b5a9e603c7`.
Each QEMU run retains its own serial log and manifest with exact source/image
identities. Earlier narrow remount/session passes on the same clean commit are
also indexed; they are separate runs, not substituted evidence for the full run.

Two earlier full attempts failed environmentally: TCP 18080 was already bound
before the network VM started (`build/c4-closeout-full-test-port-conflict.log`),
then the unchanged 30,000 ms `network-without-http` deadline expired during the
existing boot-time lifecycle churn, before any input challenge
(`build/c4-closeout-full-test-network-timeout.log`). The latter matches the
[starting-source timing investigation](VERIFICATION.md#october-19-acadae-merged-acceptance-and-roadmap-audit).
The third attempt passed on unchanged source; no deadline, marker or test was
weakened. These are variable-host-load observations, not a performance benchmark.
An initial session-fixture harness rejection of normal exception-readiness records
was corrected in `ec33eac`, with duplicate/out-of-phase/forgery regressions; its
failed manifests and `build/c4-session-gate-initial-failure.log` remain retained.

Earlier C4 commits `3a7165b` and `9f91c1b` documented successful local full suites.
Their `build/` logs are not present in this fresh worktree; the current gates
regenerate evidence rather than treating those missing files as a current run.

Rollback removes the remount command and returns to mounted-RAM inspection.
There is no disk-format or ABI change. The production changes, storage/parser
negative tests and fixture harness form one review unit: a parser-only remount
would have no device behavior, and an untested device path would not establish
its failure contract.
