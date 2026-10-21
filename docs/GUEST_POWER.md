# Guest session exit and ordered power operations (C4)

**Implemented, local evidence:** the first C4 bullet is complete for the named
reference VM. This does not close the other C4 bullets or claim remote integration.

The active native shell accepts `exit [0..255]`, `shutdown` and `reboot`.
Exit terminates the caller and its jobs; the kernel admits at most three fresh
shell replacements per boot. It does not stop unrelated services or flush media.
Replacement exhaustion or allocation failure enters independent serial inspection.

Shutdown and reboot are privileged, irreversible operations on the named Q35
reference VM. They require the designated live console shell's exact supervisor
capability, its typed Lifecycle registry entry with USE rights, and live Console
authority. Children and optional services receive neither authority. An invalid,
foreign, stale, revoked, wrong-type or wrong-rights capability returns
`USER_ERROR_INVALID_ARGUMENT` before any stop. There is no user identity/login
policy here: the local boot console is the trusted machine supervisor.

Call 66 is an additive ABI 19 extension negotiated by feature bit 128. Arguments
are supervisor handle, action (0 shutdown, 1 reboot), and four zero reserved
words. Accepted calls park the exact caller and never resume it, including on
failure. Malformed actions and extra shell arguments have no power effect.

The retained `b96291b` runs below qualify the power branch before integration with
the later native interruption work. The combined ABI preserves console interruption
at call 65/feature 64 and assigns power call 66/feature 128. Those historical runs
do not qualify the reassigned ABI or the merged source; fresh merged verification
is recorded in the [merged acceptance and criterion audit](VERIFICATION.md#october-20-bdbebf-merged-acceptance-and-roadmap-audit).
Some historical branch paths below are absent in this checkout; they are not
current evidence. The retained merged-source artifacts below supersede them.

## Ordering and bounds

`RuntimeCoordinator::advance` freezes dispatch at request admission, before
another deferred completion, ready-burst poll or service restart. The terminal
then performs these steps synchronously, without allocation:

1. Withdraw discovery and close the three-entry service supervisor. Its existing
   exact-instance stop cancels retries, revokes authority and kills/reclaims all
   members, including partial construction.
2. Attempt cleanup of every slot in the fixed-capacity process manager, including
   the shell, live children and already terminal processes. Cancel the bounded
   VFS/lifecycle/socket requests and passive TCP arrays; late replies cannot
   identify an active owner.
3. Cancel active/passive network work, remove IPv6 control polling and stop the
   device. Modern VirtIO writes status zero once and observes reset within its
   fixed poll budget. Its DMA backing remains permanently claimed after success
   and timeout. The legacy PIO device masks IRQs, requests STOP and polls its
   STOP bit; absent devices need no stop. No TCP graceful-delivery guarantee is
   added: pending application bytes are canceled.
4. Seal persistent write admission and discard cache entries. Healthy commits
   already completed synchronously; issue one final bounded ATA FLUSH without
   replaying data or creating a new snapshot. An absent persistent mount prints
   `POWER_STORAGE_UNAVAILABLE` and may stop without a storage acknowledgement.
   Existing quarantine rejects power with no I/O; dirty abandoned cache or a
   failed final flush yields unknown-outcome quarantine and preserves the last
   acknowledged RAM namespace.
5. Only after successful cleanup/drain, request Q35/ICH9 S5 or full reset. Validate
   the host/LPC IDs, ACPI enable and PMBASE before writing. The reference firmware
   uses S5 type zero; generic AML interpretation and other hardware are excluded.
   A returned request exhausts a fixed poll budget and becomes an explicit failure.

Any cleanup, device-reset, drain, unsupported-platform or power-response failure
enters `RECOVERY_CONSOLE_READY` and `recovery>`, with no subsequent userspace or
service dispatch. Inspection, exact file export and conservative read-only media
remount remain available. There is no force-power or power-retry command; host controls
remain host stops. UART and timer/input IRQ handling remain available to this
inspection path. A kernel invariant failure still follows the existing halt policy.

`POWER_PLATFORM_REQUEST` means only that the final device request is about to be
issued. It is not a successful shutdown/reset acknowledgement. Acceptance needs
the supervising QMP guest event and, for reboot, a fresh boot reading the bytes
acknowledged before reset. Media results use the storage contract's device-flush
assumptions; they do not qualify physical storage or surprise power loss.

## Acceptance checklist and retained evidence

This checklist decomposes **only the first C4 roadmap bullet**. The other recovery
parser and failure-matrix bullets have separate acceptance criteria in
[SERIAL_RECOVERY.md](SERIAL_RECOVERY.md#acceptance-checklist).

| Criterion | Implementation and required retained evidence |
| --- | --- |
| [x] Guest exit and malformed status rejection | `userspace/shell/src/parser.rs` tests; `normal_boot.rs` nonzero exit with live child, fresh commands/jobs and exact frame baseline. R. |
| [x] Shell/session restart | `session::RestartBudget`, `ProcessManager::restart_shell`; finite exhaustion, real UD2 replacement, exact frames, allocation denial and usable inspection. R/S. |
| [x] Guest shutdown | `power` syscall, shell command, coordinator and Q35 S5; ordered cleanup and QMP guest shutdown. P. |
| [x] Guest reboot | Same admission/cleanup, ICH9 reset; guest reset, fresh boot and guest-written nonce restored from generation 3 (truncate plus write). P. |
| [x] Privilege checks | `syscall` malformed-shape tests; `USER_POWER_AUTHORITY_OK` denies forged/type/rights/revoked/child/stale authority. M. |
| [x] Bounded service stopping | Production supervisor stop plus `USER_POWER_SERVICES_OK`: three live native service groups exhaust capacity, lose discovery and pending requests, then repeat cleanup to exact frames. M. |
| [x] Storage draining | `storage_under_test::commit_tests::power_drain_*` cover healthy/read-only, unavailable, quarantine, dirty cache, final-flush failure and repeated no-replay cleanup. Native live ATA flush and failed-flush recovery. P. |
| [x] Explicit failure outcomes | Host device reset exhaustion/late completion, failed-init owner retention, platform unsupported/unresponsive tests; native final-drain EIO into usable status/cat/exact export, replacement OOM/exhaustion. P/M/R/S. |

| Run | Clean source, command and exact retained artifact |
| --- | --- |
| P | Clean `b96291b`, power gate in `cargo xtask test`: `build/power-evidence/1792465240252395000/{shutdown,reboot,unavailable,failed-flush}/`. |
| M | Same full run, memory gate: `build/validation-evidence/1792464427816275000/serial-memory/`. Both new authority/service records are required, including all exhaustion and frame assertions. |
| R | Same full run, recovery gate: `build/normal-evidence/1792464903956599000/recovery/`. Also retains the three existing session-failure cases. |
| S | Same full run, session gate: `build/session-recovery-evidence/1792464954858223000/{cpu-fault,allocation-failure}/`. |

The full `cargo xtask test` passed (exit 0) on clean
`b96291b111e1e279e0e61e9f59fe83827be6445e`: 690 host Rust tests, all 52 exact-address
CPU protection probes, storage/network/SDK/memory, normal debug/release, recovery,
session failure/replacement, scripting, pipelines, power and combined workflow
gates. Eleven power-harness regressions also pass. The log is
`build/c4-power-full-test.log`; exact source, outcomes and artifact hashes are in
`build/c4-power-evidence-index.json`. The documentation follow-up changes no
Rust/Python/assembly implementation. Earlier targeted passes and failed attempts
remain retained and indexed. Formatting, strict Clippy, Markdown links, dependency
direction and lexical inventory checks pass; their output is
`build/c4-power-static-checks.log`. No remote CI result is claimed.
P's real EIO fixture dirties only the last unused sector through QMP `qemu-io`,
verifies every snapshot byte unchanged, then fails the next final flush. This
avoids QEMU's [clean-generation flush elision](https://github.com/qemu/qemu/blob/v11.1.0/block/io.c)
without adding an unacknowledged filesystem mutation. Acceptance requires the
ATA error, exact QMP device-error outcome and no guest power event after failure.
The shell retains its unchanged 32 KiB RX and 4 KiB RW limits and every probe;
lookup outlining and delayed argument decoding reduce parser register pressure.

Run `cargo xtask test-power` on clean committed source. It runs harness regressions,
builds the normal image and retains source/image/firmware/tool/profile identities,
ordered serial and QMP transcripts, commands, challenge and hashes under
`build/power-evidence/<run>/<case>/`. Disposable media is removed on every exit.
Only `status=passed` manifests count. The full `cargo xtask test` includes this
gate and the existing exit/replacement gates. No remote or physical run is claimed.

## Migration, rollback and review scope

There is no disk-format, process layout, executable budget or ABI-version change.
Older applications can ignore feature 128. The boot supervisor capability now also
authorizes machine power; it remains nondelegated. Rollback removes call/feature
66/128 and commands together with the coordinator/drain/stop paths; no data migration
is required. Retain the independent read-only inspection console.

This larger change is one boundary-spanning power contract: admitting a command
without real service/device/drain behavior would not implement shutdown. New unsafe
port access is isolated in `power_platform.rs`; it requires serialized BSP ownership
after dispatch stops, validated fixed chipset/configuration, and one bounded request.
Network stop reuses the existing admitted common-config MMIO region; DMA is never
reclaimed by reset. Negative device seams and native lifecycle probes are part of
the same review. See [ADR 0021](adr/0021-ordered-guest-power.md).

The lexical unsafe inventory is refreshed to the current merged source. Its
previous snapshot already had 41 stale source hashes at starting commit `1b2a1a4`,
as retained in `build/c4-power-inventory-provenance.json`; the refresh therefore
also records inherited context without editing those sources. This is source
provenance, not a completed semantic unsafe review. The new power-port access and
scalar runtime trap keep their local caller invariants beside each unsafe block.


## Merged-source retained qualification

The fresh complete suite passed on clean `dd4a4f0`, including the reassigned
power ABI and native interruption together. The [merged audit](VERIFICATION.md#october-20-bdbebf-merged-acceptance-and-roadmap-audit)
records the full log/index hashes and every criterion. Current retained artifacts:

| Run | Actual retained merged-source directory |
| --- | --- |
| P | `build/power-evidence/1792484666859034000/{shutdown,reboot,unavailable,failed-flush}/` |
| M | `build/validation-evidence/1792483799859777000/serial-memory/` |
| R | `build/normal-evidence/1792484279387919000/recovery/` |
| S | `build/session-recovery-evidence/1792484353992090000/{cpu-fault,allocation-failure}/` |
