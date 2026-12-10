# F3 dynamic TX — retained local evidence

Tested implementation: `bdc2a8c13bcd85ca01139623cb8188afadedf9d9`.
The [result manifest](result.json) binds exact commands, clean-source checks,
archive/log/source hashes, profile, caller audit and remaining criteria.

- [Targeted checks](targeted.txt) passed: ten production-driver cases, four new
  buffer cases, twenty grant cases, seventeen compile-fail examples, eleven power
  proof regressions, formatting, links and the scoped unsafe inventory.
- [Pinned Miri](miri.txt) passed all four new buffer tests with strict provenance
  and seed 1. [Offline setup](miri-setup.txt) built from installed Rust sources in
  temporary storage. [Kernel](clippy-kernel.txt)/[library](clippy-lib.txt) strict
  Clippy passed without lint suppression or budget changes.
- [Power gate](power.txt) passed all four cases in 59.77 seconds. Real
  [shutdown serial](power/shutdown/serial.txt) and [reboot serial](power/reboot/serial.txt)
  require allocation pin admission and terminal-reset reclamation before network
  stop. Their [shutdown monitor](power/shutdown/qmp.txt) and
  [reboot monitor](power/reboot/qmp.txt) require native guest events. Unavailable
  and failed-flush recovery also passed. Original `.log` names in the manifests
  are archived as `.txt` without changing bytes; the result records this mapping.
- [Memory gate](memory.txt) passed in 77.66 seconds with its exact
  [manifest](memory-manifest.txt) and [serial proof](memory-serial.txt): ownership,
  leases/pins, read-only imports, quotas, translation reuse and all rollback
  points return to baseline.
- The [HTTP-enabled network phase](network-with-http-manifest.txt) passed with
  [actual dynamic-TX serial execution](network-with-http-serial.txt).

The complete suite **did not pass**. Both runs completed all 613 kernel host
cases. The [first full run](initial-full-suite.txt) missed the unchanged
30-second serial-input budget in a VM with no NIC; its [serial](initial-serial-input.txt)
and [manifest](initial-input-manifest.txt) are retained. The
[full retry](full-suite.txt) missed the unchanged 60-second no-NIC serial budget
just after shell readiness, with [serial](retry-serial.txt) and
[manifest](retry-serial-manifest.txt). Neither ran the later complete gates.

The untouched starting commit `9c0bdae8d25a610621cd31ca924b125e1d61998d`
[also missed the 30-second serial-input deadline](baseline-serial.txt), this time
mid-challenge; its [manifest](baseline-input-manifest.txt) and
[serial](baseline-input-serial.txt) retain that comparison. Commits are kept under
the requested exception for unrelated environmental failures. No timer, test,
capacity or budget was increased, weakened or skipped to obtain a green result.

The focused [network command](network.txt) passed HTTP execution, then missed its
30-second no-HTTP budget during lifecycle churn ([serial](network-without-http-serial.txt),
[manifest](network-without-http-manifest.txt)). The [first baseline comparison](baseline-network.txt)
and [baseline retry](baseline-network-retry.txt) both failed earlier with
`sending on a closed channel`, before no-HTTP execution. These are not identical
baseline reproductions of the no-HTTP failure, and no complete network-gate pass
or newly established performance bound is claimed.

F3.1 has retained local evidence for its scoped owner/sharing/pinned-buffer and
current-driver-adoption criteria. F3.2 remains partial for device isolation,
translation policy and broader drivers. Physical quiescence/cache/bus qualification
is blocked on unavailable named x86_64 hardware; SMP remains outside the admitted
profile. See the [full criteria](../../FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence)
and [device contract](../../F3_DEVICE_RETIREMENT.md).
