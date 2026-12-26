# Serial recovery and C4 acceptance evidence

Current combined-source evidence is indexed in the
[merged qualification](#merged-source-retained-qualification). Earlier branch
records below are historical; missing branch artifacts are not current proof.

When the terminal shell has terminated and its three replacement attempts are
exhausted, or replacement allocation fails, the serial terminal emits
`RECOVERY_CONSOLE_READY` and offers `recovery> `. The production fallback uses
a fresh kernel-owned parser, decoder and line buffer. It requires neither the
Ring 3 shell nor graphics nor a configuration file. This does not recover from
a kernel fault or from boot rejection before the runtime terminal exists.

The handoff is irreversible for this boot. Runtime/service dispatch stops.
Initially the console inspects the **mounted RAM view**. An explicit
`mount readonly` performs bounded media reads through the storage owner.
Inspection never writes. A separate one-use local-console grant admits one
restore or repair publication; it never changes the disk's mount flag. Following a failed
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
| `backup` | Complete logical `/USER` snapshot, metadata and checksum in a bounded GFS2 v3 or v4 serial capture |
| `authorize restore`, then `restore begin` | Grant one restore attempt and clear the bounded upload buffer |
| `data OFFSET HEX` | Append 1–32 decoded bytes at the exact next decimal offset |
| `restore commit` | Validate a complete upload and publish it to the inactive snapshot slot |
| `authorize repair`, then `repair` | Validate selected media and republish it into the alternate slot |

Paths are absolute, at most 64 bytes, with the existing case-insensitive VFS
lookup. There is no quoting, relative traversal, wildcard or variable expansion.
Missing files and directories return `recovery file unavailable`. Ordinary mutation, program restart and power commands are rejected, including
`mount rw`, `shutdown` and `reboot`. `repair` and `restore begin` require their
immediately preceding explicit authorization commands. The legacy framebuffer
diagnostic parser is separate and is not reachable through this serial surface.

Input admits 80 printable ASCII bytes. Backspace edits the last byte. An
overlong line is discarded through Enter or Control+C, even if Backspace follows
the overflow; a valid truncated prefix is never executed. Control+C and an
expired escape prefix clear the entire pending line. The bounded serial-key
decoder drops unknown escape sequences and flattens bracketed-paste newlines;
paste exhaustion discards the remainder through its closing delimiter. No
history or completion is offered. CRLF submits only once. Each polling iteration
consumes at most 16 UART bytes. Read/list/export work is bounded by the existing
32-node namespace with 1 MiB files sharing 2 MiB and uses no process handles or heap allocation.
Snapshot upload uses a static 2,117,632-byte console buffer. It has no idle deadline;
Control+C, escape expiration, malformed/overflowed input or an unexpected command
clears staging and authorization. Publication is synchronous bounded ATA work;
Control+C cannot interrupt an in-progress device command.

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

For a raw whole-image copy, stop the VM and use
the existing [offline storage commands](STORAGE.md#offline-gfs2-backupexport-and-read-only-restore-s23).
Keep the original image. `restore-data` publishes a separate read-only image;
it does not activate it. Host controls remain [host stops](TERMINAL.md), without
guest shutdown or flush semantics. Selecting a recovered image requires a new
boot for an offline restore. The guest logical-volume protocol below preserves
all persistent paths, kinds and bytes, without copying unused raw disk sectors.
The normal shell's separate [ordered power path](GUEST_POWER.md) implements
service/session power operations; it does not grant power authority to recovery.

## Guest snapshot backup, restore and repair

`backup` emits `RECOVERY_BACKUP_BEGIN bytes=N`, then lowercase `hex=` lines
of 32 bytes each (the last can be shorter), then `RECOVERY_BACKUP_END`.
V3 keeps its exact 20,480 bytes and 640 lines. For larger namespaces v4
appends exactly the live payload in entry order to the 20,480-byte record.
Require exact framing, namespace bounds, the record checksum and every
page checksum before publishing or using a backup. `tools/test_recovery_transfer.py::decode_snapshot` is an
independent decoder. The snapshot contains all `/USER` file/directory metadata,
including empty files and binary bytes, plus zero padding. `/TMP`, initrd and
storage status are excluded. Its source is the currently labelled RAM/media view;
it grants no new acknowledgement about that view's durability. Serial completion
means a complete capture is available; the operator must save it externally.
This bounded GFS2 profile has no backup acknowledgement protocol with the host.

To restore a validated capture:

```text
authorize restore
restore begin           # for v4 use restore begin N with the total decimal byte count
data 0 47465332...       # actual command has 2–64 hex digits, no comments
data 32 ...             # exact next byte offset; await each bytes=N reply
...                     # upload exactly the announced byte count
restore commit
```

`restore begin` requires the immediately preceding `authorize restore`.
Authorization is the explicit action of the local serial-console operator in
this offline single-operator profile; it is not authenticated multiuser identity
or cryptographic approval. Any other command consumes that grant. During upload,
only correctly ordered data and a complete `restore commit` are admitted.
Duplicate/out-of-order/oversized/bad hex, early commit or another command aborts
and clears the upload. Each attempt consumes its grant before device I/O.
Repeat authorization and the entire upload after any failure or cancellation.
Success prints `RECOVERY_RESTORE_OK generation=N` and installs a read-only view.
The backup generation never replaces current media generation authority.

`authorize repair` immediately followed by `repair` freshly validates the media,
selects its newest complete snapshot and republishes the same persistent data to
the alternate slot. This repairs a damaged alternate and also republishes healthy
media. Success prints `RECOVERY_REPAIR_OK generation=N`. This is conservative
snapshot repair, not file salvage or reconstruction of two invalid snapshots.

Both operations rediscover the actual partition policy and require at least one
complete readable media snapshot. Read-only (`0x7e`), absent, blank, wholly
corrupt or unreadable media, exhausted generation and namespace capacity return
explicit failures without publication. Restore does not initialize a blank or
wholly corrupt volume; use a retained source and offline tooling for that case.
Complete candidate validation precedes writes. Writes target only the alternate
slot using invalidate/flush, payload/flush, committed-header/final-flush. A host
stop or device failure can leave the old or new complete snapshot, never an
acknowledged partial restore under the stated flush model. Final-publication
failure reports `outcome=unknown`, retains prior RAM bytes and publishes quarantine
status with `view=retained-ram`; inspection/export remain usable. That field
makes no claim that retained bytes were acknowledged, including after an earlier
read-only remount selected a persisted but unacknowledged mutation. New authorization permits a fresh media
scan and retry. Every return seals ordinary writes and clears temporary candidates,
cache and transfer staging. No runtime/service dispatch resumes.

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
row names missing implementation/evidence, not an external blocker. All three
implementation/failure bullets are **Implemented, local evidence** within their
separate retained branch scopes: the [power checklist](GUEST_POWER.md#acceptance-checklist-and-retained-evidence)
records lifecycle/power, and the October 20 record below records the bounded GFS2
parser/failure profile. Neither retained branch run qualifies the combined source.
No physical hardware or independent reviewer is required for this VM scope.

| Criterion | Status and retained evidence |
| --- | --- |
| [x] Guest exit, including malformed statuses | `userspace/shell/src/parser.rs` exit tests; existing process-exit syscall; normal transcript in `tools/xtask/src/normal_boot.rs` exercises nonzero exit with live child. |
| [x] Shell/session restart and cleanup | `kernel/src/session.rs` finite budget; `kernel/src/userspace.rs` exact-instance cleanup/restart validation; normal transcript checks fresh commands/jobs and exact frame baseline. Session fault fixture checks actual UD2 replacement and frame equality. |
| [x] Guest shutdown | Native supervisor-authorized Q35 path, ordered cleanup/drain and QMP guest shutdown. Exact run P in the [power checklist](GUEST_POWER.md#acceptance-checklist-and-retained-evidence). |
| [x] Guest reboot | Ordered ICH9 reset, QMP guest reset and fresh boot restoring a guest-written nonce. Run P. |
| [x] Power privilege checks | Exact live boot-console supervisor and typed Lifecycle USE/Console admission; native forged/type/rights/revoked/child/stale denials and full-slot cleanup. Run M. Recovery still rejects power commands. |
| [x] Bounded service stopping | Production supervisor stop and global teardown; three live native groups exhaust capacity, lose discovery/pending requests and return exact frames over repeated cleanup. Run M. |
| [x] Storage draining for power operations | Final bounded flush seals mutation admission and refuses quarantine/dirty replay; real ATA EIO and QMP device-error evidence enters usable inspection/export. Host storage fault tests and run P. Read-only remount still performs no flush. |
| [x] Explicit failure outcomes for complete lifecycle/power path | Stop/reset/drain/platform failures have bounded host seam tests; native final-drain failure and replacement UD2/OOM/exhaustion reach inspection without renewed dispatch. Runs P/R/S. |
| [x] Functional serial parser independent of shell/graphics | `kernel/src/recovery_console.rs`; host parser cancellation/overflow/paste tests; `cargo xtask test-recovery` and session fixtures enter the production fallback. |
| [x] Inspection | Host tests for full namespace/text/binary boundaries; ordered QEMU `status`, `ls`, `cat` responses. |
| [x] Read-only media mount | `PersistentFs::remount_read_only`; production `BlockIo` host fault tests; ordered QEMU remount, status and exact export in `test-recovery`. |
| [x] File export | Exact bounded hex encoding in parser host tests (empty through 512 bytes) and QEMU transcripts before/after remount. This command exports one file; logical-volume backup is separate. |
| [x] Guest backup | `PersistentFs::recovery_backup` emits the complete checksummed logical volume; `storage_recovery_tests.rs::backup_encodes_all_paths_kinds_bytes_and_rejects_empty_namespace` covers nested/binary/empty entries. The four passing guest cases and exact manifests are mapped in the October 20 record below. |
| [x] Guest restore | `RecoveryConsole` bounded ordered upload, `PersistentFs::recovery_restore`, complete candidate publication and readonly install; parser cancellation/overflow/replay tests and every storage publication fault. Current combined-source qualification is indexed [below](#merged-source-retained-qualification). |
| [x] Authorized guest repair | One-use exact local-console grant, fresh physical read-only-policy admission and `PersistentFs::recovery_repair`; parser wrong/cancelled/replayed grant tests and damaged-slot publication fault tests. Current combined-source qualification is indexed [below](#merged-source-retained-qualification). |
| [x] Failed shell returns to usable state | Normal nonzero exit/restart; session fixture executes four actual Ring 3 UD2 faults, checks a usable replacement after the first and inspection after finite exhaustion. |
| [x] Replacement exhaustion/allocation failure returns to usable state | Budget host tests and QEMU exhaustion; allocation fixture enables the existing real frame-allocation seam at replacement, then reads/exports session data in recovery. |
| [x] Failed optional service returns to usable state | C1's real Ring 3 exit/fault and restart-storm fixtures preserve peer authority and usable console commands, including allocation denial; see [service supervision](SERVICE_SUPERVISION.md#acceptance-checklist). |
| [x] Damaged configuration returns to usable state | Production `/USER/STARTUP.SH` loading reports malformed, unreadable and runtime-failing startup files, then accepts fresh nonce echo/pwd in both normal and validation boots. `tools/test_scripting.py` cases `syntax`, `unreadable`, `startup-runtime`; [scripting acceptance and retained manifests](SCRIPTING.md#acceptance-checklist-and-retained-evidence). Current combined-source qualification is indexed [below](#merged-source-retained-qualification). |
| [x] Unavailable device returns to usable inspection | Session fixtures boot without storage/NIC, reject remount as unavailable, then inspect/export `/TMP` and answer a fresh nonce command. This covers absent-device behavior, not hot removal/timeouts. |
| [x] Failed flush returns to usable documented state | Production commit/quarantine host tests cover final-flush failure and failed acknowledgements; `test-session-failures` injects final ATA flush EIO and requires usable normal-shell commands with unknown-outcome quarantine and mutations denied. This covers startup flush failure; entry into the fallback recovery console is not claimed. |
| [x] Interrupted recovery returns to usable state | `storage_recovery_tests.rs` interrupts every production scan/reread and publication boundary; serial transfer gate covers cancelled/malformed upload, actual host stop/reboot during upload and final ATA flush EIO with usable inspection/retry. Current combined-source qualification is indexed [below](#merged-source-retained-qualification). |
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
- `cargo xtask test-session-failures`: normal-kernel CPU-fault exhaustion, absent
  storage and injected final ATA flush failure with usable commands, as detailed below.
- `cargo xtask test-session-recovery`: negative Python harness tests, then two
  disposable normal-image fixtures from clean committed source. `cpu-fault`
  injects only a shell UD2 command; `allocation-failure` enables the existing
  allocator seam and fails the first replacement allocation. Both use absent
  optional storage/NICs and require usable recovery after failed remount.

The full `cargo xtask test` includes `test-recovery` (including the three
session-failure cases) and `test-session-recovery`. Manifests under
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

The failure matrix below adds CPU-fault-to-command, absent-device and real ATA
flush-error integration. These retained branch runs do not qualify the merged
source. The later [C1 merged-source audit](VERIFICATION.md#october-19-aoapaq-merged-acceptance-and-roadmap-audit)
qualifies optional-service failure. The [C3 scripting evidence](SCRIPTING.md#acceptance-checklist-and-retained-evidence)
qualifies damaged guest startup configuration. The October 20 record below
supersedes its then-open guest media-recovery integration criterion.

## C4 failure acceptance checklist

This checklist covers the third C4 bullet in [Stage 7](../ROADMAP.md#c4--session-shutdown-and-recovery),
including its previous remaining integration criteria. **Implemented, local evidence**
for the bounded GFS2 reference-VM profile; see the October 20 record below. There is no physical-machine, reviewer or wall-clock
dependency for the named VM scope.
Host component tests are retained evidence for their named boundaries, rather
than substitutes for guest service/configuration/media-recovery execution.

- [x] **Failed shell, returning to usable commands.** Existing normal acceptance
  (`tools/xtask/src/normal_boot.rs`) exits a shell with status 1 and a live child,
  checks a fresh shell and exact frame baseline. `recovery_boot.rs` exhausts
  replacements into inspection/export. The new `recovery_failures.rs` additionally
  executes a real `UD2` at the shell ELF entry four times: exactly three
  `SHELL_SESSION_RESTARTED` records precede exhaustion and `RECOVERY_CONSOLE_READY`.
  It then requires a fresh challenge read, session-file read, healthy status,
  rejected repair, exact hex export and help. This tests the actual exception
  dispatcher and runtime handoff; it does not qualify every CPU fault or runtime
  shell-allocation failure. The separate `test-session-recovery` allocation
  fixture covers that failure. Retained targeted run: `ShellFault` below.
- [x] **Failed optional service, returning to usable commands.** C1 now has a
  real process-manager/runtime adapter and independently owned Ring 3 groups.
  `service_probe` covers exit/fault, bounded retries, cleanup and surviving peer
  authority/queued messages. `service_console_probe` drives actual shell commands
  during the storm, after exhaustion and under allocation denial. The clean
  `f89c9bd` full gate passes, including existing allocator-free recovery fixtures;
  see [fresh evidence](VERIFICATION.md#october-19-aoapaq-merged-acceptance-and-roadmap-audit)
  and the [service acceptance checklist](SERVICE_SUPERVISION.md#acceptance-checklist).
- [x] **Damaged configuration, returning to usable commands.** The production
  shell loads optional `/USER/STARTUP.SH` before readiness, diagnoses load,
  parse and runtime failures, and returns to input. `tools/test_scripting.py`
  writes real GFS2 startup fixtures: `syntax` rejects an unclosed block before
  its preceding `echo MUST_NOT_EXECUTE` can run; `unreadable` reports a directory
  named `STARTUP.SH`; `startup-runtime` reports failed `cd` and an undefined
  variable. Each normal/validation case requires the exact path/line diagnostic,
  readiness, a fresh nonce echo and `pwd` returning `/`. Retained clean merged
  `6be6680fbde26b2ebea9d571184d9b2738dbb189` manifests and serial logs are under
  `build/scripting-evidence/1792431717037939000/{normal,validation}/{syntax,unreadable,startup-runtime}/`.
  Fifteen `script::tests` additionally cover admission before effects, every
  selected read failure, source/work exhaustion, balanced closes and a fresh
  invocation after malformed startup. The scripting harness rejects omitted,
  reordered, forged and wrong-owner evidence, effects before admission and
  post-readiness faults. See the [startup policy](SCRIPTING.md#startup-configuration-and-failure-policy)
  and [scripting acceptance](SCRIPTING.md#acceptance-checklist-and-retained-evidence).
  These retained runs do not qualify the current combined source.
- [x] **Unavailable device, returning to usable commands.** `MissingDisk` omits
  the selected PCI storage controller and data disk, requires
  `PCI_STORAGE_CONTROLLER_UNAVAILABLE` and `PERSISTENT_STORAGE_UNAVAILABLE`, then
  reads the fresh challenge, session file and `state=error` through Ring 3.
  Persistent create is denied and its path remains absent; `net` reports the
  also-absent NIC and `uname` still works. This is absent-device boot behavior,
  without a hot-unplug/reset or physical-controller claim. Retained run below.
- [x] **Failed flush, returning to usable commands.** `FailedFlush` uses QEMU
  `blkdebug` to return EIO on the third flush during fresh-volume creation (final
  snapshot publication). The unchanged ATA driver must emit its completion error,
  followed by `PERSISTENT_STORAGE_QUARANTINED outcome=unknown`. The normal shell
  must read the unique challenge, session data and all four quarantine status
  fields, reject create, observe the path absent and execute `uname`.
  No successful create/restore/ready storage record is accepted. This is a
  startup flush failure, not live device removal or physical power loss.
  `kernel/src/storage_tests.rs` also covers final-flush errors before/after media
  publication with complete old/new snapshots. Retained QEMU and host runs below.
- [x] **Interrupted offline recovery and repeatable inspection, bounded slice.**
  `tools/xtask/src/storage_transfer.rs` kills actual transfer children at all
  eight backup/restore publication steps, repeats interruptions, preserves the
  source and accepts only absent or complete output. Nine transfer tests passed
  in `build/c4-transfer-targeted.log`. The production storage-seam test
  `failed_flush_after_damaged_slot_recovery_leaves_usable_readonly_console`
  starts with a damaged inactive slot and fails two distinct-payload commits,
  before/after final-flush persistence, driving the real recovery parser 32 times
  per failure. After a persisted but failed commit, the next mount can have two
  valid slots; that second attempt is an ordinary commit, not another repair.
  The test checks cancelled/overflow input,
  unknown status, exact 512-byte export, mutation denial, usable help, unchanged
  namespace and no additional I/O. A fresh mount selects complete bytes.
  The 24 storage tests, including seeded partial-read/repair schedules, passed
  in `build/c4-storage-targeted.log`.
- [x] **Interrupted guest media recovery integration.** New production guest
  restore/repair paths, full bounded snapshot capture/upload and the
  `test-recovery-transfer` gate now implement the missing paths. The gate checks
  actual host stop/reboot during incomplete upload, final ATA flush EIO during
  distinct-payload restore and authorized repair, retained prior RAM bytes, quarantine, usable commands,
  fresh authorized retry, repair, read-only remount and independent post-stop
  media decoding. Host backend tests additionally interrupt every read and
  write/flush boundary, including damaged-slot repair. The October 20 manifests below retain the native proof.
- [x] **Return to a usable documented state for every listed failure.** Shell
  CPU faults end in the frozen read-only RAM view; unavailable storage and flush
  errors leave the normal shell usable with persistent mutations denied. Offline
  recovery preserves the source and publishes only complete new destinations.
  Service/configuration have native fixtures. Guest transfer failures leave the
  console usable for exact export/status/help, fresh authorized retry and remount;
  every listed case passed in the complete October 20 suite below.

## Failure runner and retained local evidence

Run `cargo xtask test-session-failures` on clean committed source. It builds the
normal image, runs the three cases above and restores the ordinary image even
after a failed assertion. `cargo xtask test-recovery` now runs these cases after
its existing exit/exhaustion acceptance; `cargo xtask test` includes that gate.
There are no new kernel fault hooks, shell commands, permissions, executable
budgets, ABI or disk-format changes. The test-only image mutation replaces the
initrd README with a per-run challenge and, for `ShellFault` only, replaces the
file-backed RX entry instruction with two UD2 bytes. ELF and initrd admission
remain unchanged. The original initrd and compiled shell remain intact.

Each case retains `manifest.txt`, `serial.log` and `qemu.log` under
`build/session-failure-evidence/<run-id>/<case>/`. Manifests identify the clean
source commit, image and initrd hashes, exact command, challenge, patched entry,
reference environment and final outcome/log hashes. The flush case additionally
retains its deterministic `blkdebug.conf`, using QEMU's
[error injection state machine](https://github.com/qemu/qemu/blob/v11.1.0/block/blkdebug.c).
Only `status=passed` is a successful proof; preflight failures leave incomplete
manifests. Each VM has a 120-second deadline and must stay alive 500 ms after the
final reply. Host termination remains a host stop without durability semantics.
Only the normal boot image and one disposable data image are reused; per-run
binary images are not retained. The generated initrd fixture is removed after
copying into the boot image. All artifacts are ignored by Git.

On October 19, clean `ecf837f` passed all three cases with matching
`genos-q35-tcg-v4` environment (Rust 1.97.0, QEMU 11.1.2):

| Case | Retained directory under `build/session-failure-evidence/` |
| --- | --- |
| Shell CPU faults | `1792415342211194000/ShellFault/` |
| Absent storage | `1792415346190921000/MissingDisk/` |
| Final ATA flush EIO | `1792415352297071000/FailedFlush/` |

Aggregate targeted output is `build/c4-session-targeted-flush.log`. Earlier
failed runs on `491104f` and `b9f93af` remain retained: the new parser initially
rejected the legitimate exception-admission records before reaching the fault
fixture. The runner now requires those exact ordered admission records.
Host regressions mutate every required response by omission, duplication and
substitution; check CPU vector/CPL/RIP/stack, post-completion faults and false
storage acknowledgements; and reject truncated/duplicate/exhausted fixtures
without altering unrelated file bytes. These checks and the end-to-end runner
are kept together in one module so the negative tests consume the actual
acceptance contract; this accounts for the larger test-only diff.

Reverting this failure runner removes its acceptance cases but changes no guest
behavior or existing disk. Remote CI execution is not claimed.

Full `cargo xtask test` passed on clean `8ce0c67`: 478 kernel, 37 shell and 71
xtask host tests; storage/network/SDK/memory phases; all 52 exact-address CPU
protection probes; normal debug/release acceptance; exit/exhaustion recovery;
and all three new failure cases. Aggregate output is retained in
`build/c4-failure-full-test.log`. That run's failure cases are
`1792416403602964000/ShellFault/`, `1792416407305273000/MissingDisk/` and
`1792416413239545000/FailedFlush/` under the same evidence root above.
The follow-up clarifies the host test's commit/recovery distinction and rejects
stray successful-commit records in quarantined/unavailable cases. It does not
change guest code or relax evidence requirements.

## October 20 guest transfer close-out qualification

Implementation adds the logical-volume protocol above without an ABI or disk-format
change. `cargo xtask test-recovery-transfer` runs eight negative Python harness tests
and four normal-kernel QEMU cases (`roundtrip`, `failed-flush`, `failed-repair`,
`host-stop`),
retaining source/profile/image hashes, exact commands, serial logs, checksummed
capture identity and independent selected-snapshot results under
`build/recovery-transfer-evidence/<run-id>/`. Disposable disk images are removed
on success and failure. The gate is included in `cargo xtask test-recovery` and
therefore the complete `cargo xtask test`.

Full `cargo xtask test` passed (exit 0) on clean
`a938e7de1cc5ceade87fcd05dfe8e4701210fb16`: 690 host Rust tests (27 ABI,
526 kernel, 53 shell, 84 xtask), all 52 exact-address CPU protection probes,
storage/network/SDK/allocation gates, normal debug/release acceptance, every
C4 failure/transfer/session case, all ten scripting cases, both pipeline modes
and the end-to-end console workflow. Every retained VM environment matched
`genos-q35-tcg-v4`, Rust 1.97.0, QEMU 11.1.2 and pinned firmware.
Strict kernel library/tests, normal kernel and xtask Clippy, formatting and
Markdown links also passed.

| Criterion | Retained local proof on `a938e7d` |
| --- | --- |
| Full suite, named host negative/exhaustion/cleanup tests | `build/c4-closeout-full-test.log` |
| Inspection/export/read-only remount and shell restart exhaustion | `build/normal-evidence/1792463470498205000/recovery/` |
| Whole logical-volume backup/restore, authorization/replay denial, cancelled and malformed uploads, exact bytes and post-stop media selection | `build/recovery-transfer-evidence/1792463522738074000/roundtrip/` |
| Interrupted guest restore and repair, unknown outcome, retained source, usable commands and fresh authorized retry/remount | `build/recovery-transfer-evidence/1792463522738074000/{failed-flush,failed-repair}/` |
| Actual host stop during incomplete upload, fresh boot and identical source snapshot | `build/recovery-transfer-evidence/1792463522738074000/host-stop/` (includes `restart/`) |
| Failed shell, absent controller/NIC, final ATA flush failure with usable shell | `build/session-failure-evidence/{1792463507909199000/ShellFault,1792463511875449000/MissingDisk,1792463516653680000/FailedFlush}/` |
| Real UD2 replacement/exhaustion and replacement allocation failure | `build/session-recovery-evidence/1792463545519240000/{cpu-fault,allocation-failure}/` |
| Optional-service exit/fault/restart storm with peer authority, live console and reclamation | `build/validation-evidence/1792462789568081000/serial/manifest.txt`; linked serial log requires `USER_SERVICE_GROUPS_READY` and `USER_SERVICE_CONSOLE_READY` |
| Malformed, unreadable and runtime-failing guest startup config; fresh nonce/pwd afterward | `build/scripting-evidence/1792463580291100000/{normal,validation}/{syntax,unreadable,startup-runtime}/` |

Each directory retains its source/profile/image identities, serial log and passed
manifest; transfer cases retain complete framed backups in the serial log,
fixture/backup hashes and independent selected-snapshot results. The artifact/hash
index at `build/c4-closeout-evidence-index.json` records these exact paths, targeted
passes, earlier failed attempts and subsequent final-commit qualification.
The earlier failures are retained: the first new harness rejected the existing
ordered `RECOVERY_BOUNDARY_OK` boot record; the second found that a latched ATA
ERR prevented all further read/retry commands after failed flush. The harness now
requires that record explicitly, and ATA admits a new command only while nonbusy,
ready, with no pending data or device fault. Every new data/completion error still
fails. No existing deadline, budget or proof was weakened.

A follow-up status regression, retained in `build/c4-diagnostic-targeted.log`,
remounts persisted-but-unacknowledged bytes, fails a later restore before and
during publication, and asserts retained exact bytes/session files and
`view=retained-ram`. Ordinary runtime rollback keeps `view=last-acknowledged`.
The guest failure gates require the new neutral view field too. The final clean
commit's complete rerun is retained at `build/c4-final-full-test.log` and its exact
source/result is in the same evidence index.

Revert the transfer parser, storage APIs and gate together to return to read-only
inspection; existing images remain compatible. The power/lifecycle implementation
from the other branch is documented separately in [GUEST_POWER.md](GUEST_POWER.md);
its retained qualification and this transfer qualification are separate historical
runs, not a complete-suite qualification of the combined source.


## Merged-source retained qualification

The fresh complete `cargo xtask test` passed on clean `dd4a4f0`, with power,
native interruption and recovery transfer combined. The [merged criterion audit](VERIFICATION.md#october-20-bdbebf-merged-acceptance-and-roadmap-audit)
records every C4 requirement, full output and artifact-index hashes. Some
historical branch paths above, including the October 20 `a938e7d` close-out
index and transfer run, are absent locally. They are not current evidence; the
following real retained merged-source artifacts supersede them:

| Criterion | Retained merged-source directory |
| --- | --- |
| Independent inspection, exact export, read-only mount and exit/restart | `build/normal-evidence/1792484279387919000/recovery/` |
| Backup/restore, one-use authorization, repair, interruption and source preservation | `build/recovery-transfer-evidence/1792484331379861000/{roundtrip,failed-flush,failed-repair,host-stop}/` |
| Failed shell, absent storage/NIC and final flush EIO | `build/session-failure-evidence/1792484316860356000/ShellFault/`, `build/session-failure-evidence/1792484320795494000/MissingDisk/`, `build/session-failure-evidence/1792484325426788000/FailedFlush/` |
| UD2 replacement/exhaustion and allocation failure | `build/session-recovery-evidence/1792484353992090000/{cpu-fault,allocation-failure}/` |
| Optional-service exit/fault/storm, peer authority and live commands | `build/validation-evidence/1792483590109108000/serial/` |
| Malformed/unreadable/runtime-failing startup files | `build/scripting-evidence/1792484388650404000/{normal,validation}/{syntax,unreadable,startup-runtime}/` |
| Power privilege, service stopping, storage drain and failure outcomes | `build/validation-evidence/1792483799859777000/serial-memory/` and `build/power-evidence/1792484666859034000/` |

Every listed manifest passed on clean merged source. The same bounded GFS2,
trusted local-console, existing-valid-media and reference-VM limits still apply.
