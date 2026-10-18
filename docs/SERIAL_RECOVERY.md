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

The failed optional-service, damaged-configuration, unavailable-device,
failed-flush and interrupted-media-recovery integration matrix remains open.
This slice proves inspection after actual shell exit/restart exhaustion; it does
not qualify arbitrary CPU faults. Reverting it restores the previous halt after
restart failure; it changes neither disk format nor application ABI.
