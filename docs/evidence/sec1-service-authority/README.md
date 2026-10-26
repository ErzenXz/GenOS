# SEC1 supervised endpoint authority

Implementation `5cdd09f` selects EndpointService before publishing a supervised
member, denies ambient filesystem/output/discovery/network/spawn entry, rechecks
deferred VFS policy and blocks ambient PID connections to service endpoints.
The [criterion map](../../SECURITY.md#sec1sec2-acceptance-checklist-and-evidence-map)
keeps SEC1 partial: call-55/other developer launch migration, general delegation/
egress and broader hostile cross-process/mixed-pressure campaigns remain.
Independent review requires an independent reviewer and stays Blocked.

`targeted.txt` and `targeted-result.json` retain a clean committed-source run:
743 kernel tests, 137 xtask tests, strict kernel library and memory-test target
Clippy, eleven unsafe-inventory and nine unsafe-review regressions, and matching
718-site inventory/review coverage. Two F7.2 references whose test sources changed
are rebound to this actual execution; that gate is not promoted.

The added Ring 3 fixture attempts 245 denied call numbers eight times (1,960),
uses the pregranted receive handle, rejects forged/wrong-role/stale handles,
exhausts a four-message endpoint queue, rejects an injected deferred VFS read
once and checks exact frame/process/handle cleanup. Most denied-call arguments
are zero; WRITE, compatibility read, PID connect and UDP socket open use valid
arguments. This is a bounded admission campaign, not general syscall fuzzing.
`memory.txt` / `memory-result.json` record the targeted locked QEMU run;
`full.txt` / `full-result.json` record the complete `cargo xtask test` run on
clean `3fe9d02a11c1648977957d229e7cc9ebf199a649`, exit zero. The tree was clean
before and after execution. Total elapsed time was 3,647.521 seconds, including
the wrapper's approximately 297-second machine-lock wait. No full-suite retry,
source correction, test skip or budget relaxation was needed.

`targeted-memory/` and `full-memory/` retain both raw serials, QEMU output and
manifests. Each reports `genos-q35-tcg-v4`, TCG, an empty working-tree status and
the same tested source commit. Each contains the complete new proof exactly once
before `USER_SERVICE_GROUPS_READY`. Host policy/strict parser regressions and
normal-image marker exclusion accompany the real Ring 3 execution.

The full suite also passed 188 CPU protection probes (48 groups), normal debug,
release and recovery boots, storage selection/transfer, SDK execution, session
failure/recovery, ten scripting cases, both pipeline modes, console modes, four
power cases, the console workflow and five VirtIO cases. `boot-manifests.json`
retains 14 passing boot records including the separate targeted run;
`harness-manifests.json` retains 261 passing outcome/source records for unchanged
gates. `protection-manifests.txt` retains the profile-specific protection records.
Those records are not a full raw archive of unrelated tests. `summary.json`
indexes the scope. Generated images, source archives, compiler/SDK output and
unrelated raw serials are excluded.

The only changed unsafe construct is the validation ELF assembly. Its 17-byte
pathname is inside the RX/RW ELF layout's single data page; report/message scratch
remains within that page. Other unsafe inventory changes are source context or
line movement. No ABI, disk format, test budget or existing proof is removed.

After output cleanup, verify retained bytes from this directory with
`shasum -a 256 -c SHA256SUMS`. Hash consistency is not independent review or an
authenticity signature. `cleanup.json` records the removed regenerable output.

Remaining: call-55/other developer launch migration, general delegation/egress
and broader hostile cross-process/mixed-pressure campaigns. Independent review
stays Blocked. SEC1 remains Partial; service identity/authentication and hardware
qualification are not supplied by this bounded reference-VM slice.
