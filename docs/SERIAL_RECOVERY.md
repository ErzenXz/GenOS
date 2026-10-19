# Serial recovery inspection (C4 partial)

When the terminal shell has terminated and its three replacement attempts are
exhausted, or replacement allocation fails, the serial terminal emits
`RECOVERY_CONSOLE_READY` and offers `recovery> `. The production fallback uses
a fresh kernel-owned parser, decoder and line buffer. It requires neither the
Ring 3 shell nor graphics nor a configuration file. This does not recover from
a kernel fault or from boot rejection before the runtime terminal exists.

The handoff is irreversible for this boot. Runtime/service dispatch stops; the
console borrows the existing RAM VFS immutably. It issues no storage commands,
does not flush, and does not change the disk's mount flag. This is inspection of
the **mounted RAM view**, not a read-only remount of media. Following a failed
commit, files retain the last acknowledged snapshot while media can contain a
newer unacknowledged snapshot. `status` preserves that distinction through the
existing `/STORAGE.STATUS` contents. See [storage outcomes](STORAGE.md#commit-and-recovery).

| Command | Result |
| --- | --- |
| `help` | Commands and view limitation |
| `status` | `view=mounted-ram access=readonly`, then storage status, or an unavailable diagnostic |
| `ls` | Every mounted node except root, including nested paths, kind and byte count |
| `cat /PATH` | File text, LF-separated and wrapped at 80 bytes; control/extended bytes become `?` |
| `export /PATH` | Exact file bytes encoded as lowercase hex |

Paths are absolute, at most 64 bytes, with the existing case-insensitive VFS
lookup. There is no quoting, relative traversal, wildcard or variable expansion.
Missing files and directories return `recovery file unavailable`. All commands
that could mutate state, restart programs or control power are rejected,
including `repair`, `restore`, `shutdown` and `reboot`. The legacy framebuffer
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
while the frozen view is still available. This is file export, without volume
metadata, a checksum or an acknowledgement of durable backup publication.

For a whole-image backup, restore or conservative repair, stop the VM and use
the existing [offline storage commands](STORAGE.md#offline-gfs2-backupexport-and-read-only-restore-s23).
Keep the original image. `restore-data` publishes a separate read-only image;
it does not activate it. Host controls remain [host stops](TERMINAL.md), without
guest shutdown or flush semantics. Selecting a recovered image requires a new
boot; guest remount, backup/restore, authorized repair, service restart and
ordered shutdown remain open C4 work.

## Local verification

`cargo test -p kernel --lib recovery_console` checks exact binary export through
the 512-byte limit, empty files, text sanitization, full namespace inspection,
unavailable/quarantined status fixtures, missing files, mutation denial, input
overflow/paste exhaustion and cancellation cleanup with repeated usable commands.
The status fixtures do not inject a real failed device operation.

`cargo xtask test-recovery` builds a normal image, runs the existing real shell
acceptance and fresh per-run challenge, consumes the remaining restart budget,
and requires ordered serial inspection/export, rejected mutation/power commands,
missing-file errors, overflow rejection, cancellation and a final usable help
response. It retains serial logs, image/source identities, environment and outcome
under `build/normal-evidence/`, with latest copies at `build/serial-recovery.log`
and `build/normal-recovery-manifest.txt`. It uses a disposable data image. The
full `cargo xtask test` includes this gate; harness tests reject missing,
duplicate, out-of-order and forged response evidence.

Full `cargo xtask test` passed on clean `9f91c1b` on October 19, 2026, with
350 kernel, 15 shell and 59 xtask host tests, the storage/network/SDK/memory
phases, six CPU protection probes, normal debug/release acceptance and serial
recovery. Aggregate output is retained at `build/c4-recovery-full-test.log`.
The recovery run is retained at
`build/normal-evidence/1792367101406948000/recovery/`; its manifest records the
exact commit, empty working-tree status, image/serial hashes and matching
`genos-q35-tcg-v4` environment (Rust 1.97.0, QEMU 11.1.2). Targeted commands above,
strict kernel/xtask Clippy, formatting and Markdown link checks also passed.
This is retained local evidence, without a remote CI or integration claim.

The failure matrix below adds CPU-fault-to-command, absent-device and real ATA
flush-error integration. Optional-service, damaged guest configuration and
interrupted guest media-recovery integration remain open. Reverting the parser
restores the previous halt after restart failure; it changes neither disk format
nor application ABI.

## C4 failure acceptance checklist

This checklist covers the third C4 bullet in [Stage 7](../ROADMAP.md#c4--session-shutdown-and-recovery),
including its previous remaining integration criteria. **Status: Partial.**
The item remains unchecked because three native integration criteria still lack
implementation/evidence. There is no physical-machine, reviewer or wall-clock
dependency here; the missing work is the runtime integration stated below.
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
  shell-allocation failure. Retained targeted run: `ShellFault` below.
- [ ] **Failed optional service, returning to usable commands.** Seven
  `kernel/src/supervision.rs` tests cover crash storms, every partial start failure,
  exhaustion, stream reclamation, retained peer bytes and console/lifecycle handle
  authority; output is `build/c4-service-targeted.log`. The component has no
  process-manager/runtime adapter, independently owned Ring 3 service group or
  active boot service to fail. Remaining: that adapter and a real service failure,
  bounded retry/cleanup, surviving peer and continuously usable shell/recovery
  transcript. See [service integration](SERVICE_SUPERVISION.md#local-evidence-and-remaining-integration).
- [ ] **Damaged configuration, returning to usable commands.** Fourteen
  `userspace/shell/src/script.rs` tests include an actual malformed host startup
  file followed by a fresh successful invocation, admission before effects,
  every selected read failure, source/work exhaustion and balanced closes.
  Output is `build/c4-config-targeted.log`. The active shell does not invoke this
  engine or load a guest startup file. Remaining: guest configuration policy,
  status/syscall adapter within the unchanged validation image budget, malformed
  and unreadable guest files and subsequent usable prompt evidence. See
  [scripting integration](SCRIPTING.md#remaining-integration). Unused initrd
  `USER.TXT` bytes are not a damaged-configuration recovery proof.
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
- [ ] **Interrupted guest media recovery integration.** The offline and host
  device-model proofs above do not interrupt a running guest remount/restore/
  authorized-repair operation. The guest inspection console cannot issue those
  operations. Remaining: implement that C4 recovery path, interrupt it, re-enter
  documented inspection/retry with a preserved complete source, and retain the
  native transcript and selected-snapshot check. No guest activation or
  interrupted remount result is claimed.
- [ ] **Return to a usable documented state for every listed failure.** Shell
  CPU faults end in the frozen read-only RAM view; unavailable storage and flush
  errors leave the normal shell usable with persistent mutations denied. Offline
  recovery preserves the source and publishes only complete new destinations.
  Service, configuration and guest recovery cases above must also pass before
  this criterion or the roadmap item can be checked.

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
