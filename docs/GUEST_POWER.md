# Guest session exit and ordered power operations (C4)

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

Call 65 is an additive ABI 19 extension negotiated by feature bit 64. Arguments
are supervisor handle, action (0 shutdown, 1 reboot), and four zero reserved
words. Accepted calls park the exact caller and never resume it, including on
failure. Malformed actions and extra shell arguments have no power effect.

## Ordering and bounds

`RuntimeCoordinator::advance` freezes dispatch at request admission, before
another deferred completion, ready-burst poll or service restart. The terminal
then performs these steps synchronously, without allocation:

1. Withdraw discovery and close the three-entry service supervisor. Its existing
   exact-instance stop cancels retries, revokes authority and kills/reclaims all
   members, including partial construction.
2. Attempt cleanup of every slot in the four-entry process manager, including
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
remount remain available. There is no force-power or retry command; host controls
remain host stops. UART and timer/input IRQ handling remain available to this
inspection path. A kernel invariant failure still follows the existing halt policy.

`POWER_PLATFORM_REQUEST` means only that the final device request is about to be
issued. It is not a successful shutdown/reset acknowledgement. Acceptance needs
the supervising QMP guest event and, for reboot, a fresh boot reading the bytes
acknowledged before reset. Media results use the storage contract's device-flush
assumptions; they do not qualify physical storage or surprise power loss.

## Acceptance checklist and retained evidence

This checklist decomposes **only the first C4 roadmap bullet**. The other recovery
parser and failure-matrix bullets retain their own unfinished criteria in
[SERIAL_RECOVERY.md](SERIAL_RECOVERY.md#acceptance-checklist).

| Criterion | Implementation and required retained evidence |
| --- | --- |
| [x] Guest exit and malformed status rejection | `userspace/shell/src/parser.rs` tests; `normal_boot.rs` nonzero exit with live child, fresh commands/jobs and exact frame baseline. |
| [x] Shell/session restart | `session::RestartBudget`, `ProcessManager::restart_shell`; `test-recovery` finite exhaustion; `test-session-recovery` real UD2 replacement, exact frames, allocation denial and usable inspection. |
| [ ] Guest shutdown | `power` syscall, shell command, coordinator and Q35 S5; `test-power` requires ordered cleanup and QMP guest shutdown. Native run pending. |
| [ ] Guest reboot | Same admission/cleanup, ICH9 reset; `test-power` requires guest reset, fresh boot and guest-written nonce restored from generation 3 (truncate plus write). Native run pending. |
| [ ] Privilege checks | `syscall` malformed-shape tests; validation `USER_POWER_AUTHORITY_OK` denies forged/type/rights/revoked/child/stale authority. Native run pending. |
| [ ] Bounded service stopping | Existing production supervisor stop plus `USER_POWER_SERVICES_OK`: three live native service groups exhaust capacity, lose discovery and pending requests, then repeat cleanup to exact frames. Native run pending. |
| [ ] Storage draining | `storage_under_test::commit_tests::power_drain_*` cover healthy/read-only, unavailable, quarantine, dirty cache, final-flush failure and repeated no-replay cleanup. `test-power` covers live ATA flush and failed-flush recovery. Native run pending. |
| [ ] Explicit failure outcomes | Host device reset exhaustion/late completion and platform unsupported/unresponsive tests; native final-drain EIO into usable status/cat/exact export; existing replacement OOM/exhaustion. Native run pending. |

Run `cargo xtask test-power` on clean committed source. It runs harness regressions,
builds the normal image and retains source/image/firmware/tool/profile identities,
ordered serial and QMP transcripts, commands, challenge and hashes under
`build/power-evidence/<run>/<case>/`. Disposable media is removed on every exit.
Only `status=passed` manifests count. The full `cargo xtask test` includes this
gate and the existing exit/replacement gates. No remote or physical run is claimed.

## Migration, rollback and review scope

There is no disk-format, process layout, executable budget or ABI-version change.
Older applications can ignore feature 64. The boot supervisor capability now also
authorizes machine power; it remains nondelegated. Rollback removes call/feature
65/64 and commands together with the coordinator/drain/stop paths; no data migration
is required. Retain the independent read-only inspection console.

This larger change is one boundary-spanning power contract: admitting a command
without real service/device/drain behavior would not implement shutdown. New unsafe
port access is isolated in `power_platform.rs`; it requires serialized BSP ownership
after dispatch stops, validated fixed chipset/configuration, and one bounded request.
Network stop reuses the existing admitted common-config MMIO region; DMA is never
reclaimed by reset. Negative device seams and native lifecycle probes are part of
the same review. See [ADR 0021](adr/0021-ordered-guest-power.md).
