# N2 incoming errors and DNS continuation

The [criterion map](../../IPV6.md#n2-acceptance-checklist-and-retained-evidence-map)
keeps N2.1–N2.4 Partial. This directory retains bounded incoming ICMPv6 UDP
error matching and the subsequent native AAAA lookup slice; neither provides
IPv6 Ring 3 sockets or general IPv6 host conformance.

## Incoming error host evidence

`cargo test -p kernel --lib ipv6` passed 47 tests, including four
`udp_icmp_errors_*` regressions. [Raw output](ipv6-host.txt) and
[tested source hashes](icmp-source.json) identify the implementation before its
first commit. Tests cover supported types/codes, request sizes zero/one/128,
complete-quote matching, mutable IP fields, every truncation (also rechecksummed),
foreign/malformed tuples, unsupported codes, extended quotes, unsent requests,
terminal result preservation, cancel/replay, link-local delivery, router expiry
and cleanup. PTB cases establish notification ownership, not working PMTU.

## AAAA implementation and host checks

The shell adds `dns --aaaa NAME [SERVER_IPV4 PORT]`; its existing A syntax,
owned IPv4 UDP transport and resource bounds remain. The native fixture and
ordered transcript require distinct A/AAAA wire replies and success, wrong-ID,
silence and recovery cases. The normal no-NIC profile checks refusal. IPv6-only
DNS still requires IPv6 endpoints/configuration; native probes remain A-only.

- [Shell host suite](shell-host.txt): 64 passed, including both-family owned
  socket failure/timeout/malformed/success cleanup and formatter exhaustion.
- [xtask host suite](xtask-host.txt): 138 passed, including fixture truncation,
  wrong-ID/silence and native transcript ordering.
- [Kernel library strict Clippy](kernel-clippy.txt): passed.

Source review verified bounds, fixed output storage and unchanged socket cleanup.
The source-review manifests refresh these eleven changed source files and all
moved shell unsafe-site locations. All 719 lexical unsafe constructs remain
byte-identical; the identity refresh does not claim a new semantic safety proof.
A temporary writable Cargo cache reuses existing cached crate sources/archives;
it permits missing small test dependencies without modifying dependencies or
writing the normal cache outside this worktree. The passing committed full run and native DNS evidence are recorded below.


## First committed acceptance and proof refresh

The first [full attempt](full-attempt-1.txt) on clean `7d7c30c` stopped at F7.2:
the added native DNS assertions changed `normal_boot.rs`, whose repetition-budget
proof pinned the historical file. [Result](full-attempt-1.json) retains that
failure. The unchanged named proof was [rerun](guarantee-proof.txt) successfully
on that clean commit; its [record](guarantee-result.json) pins the current source.
Only this proof's execution pointer is refreshed in `F72_GUARANTEES.json`.
No test, budget, source-identity rule or assertion is relaxed.


## Keep AAAA inside the existing shell image budget

A direct shell link without the required xtask flags [failed](shell-link-unpinned-failed.txt).
The [pinned link](shell-link-pinned-failed.txt) also failed the unchanged eight-page
text limit: 33,252 bytes versus 32,768. DNS now retains its encoded question for
answer validation, initializes exact query fields, preflights hostnames without
building a discarded query, shares the ping/DNS argument path and formats AAAA
directly into fixed output. All byte/label/compression/record/socket bounds remain.
The compression end offset uses zero as an absent sentinel; valid names start
at or beyond DNS offset 12, and checked arithmetic is retained.

The final exact-xtask-flags validation shell [links](shell-link-fixed.txt) with
32,756 text bytes (12 bytes spare), within the existing linker assertions. The
[link map](shell-size-map.txt) and [source hashes](shell-size-source.json) retain
the measured pre-commit source. No compiler flag or budget changed. The final
[shell host suite](shell-host-fixed.txt) passes 65 tests, including hostname
lengths 63/64 and 110/111, empty/dotted/hyphen boundaries and all 256 byte values.
The review identities refresh only these three changed source files and moved
shell-site positions; all unsafe construct digests remain identical.

The second full wrapper queued before this size correction and captured
`08a5817` at queue entry. The lock was acquired after the size-fix commit;
[lock observation](lock-source.json) recorded clean `c210c73`, matching every
retained native manifest. No source changed during execution. The unmodified
[wrapper result](wrapper-result.json) retains its queue-entry commit; the
[acceptance record](full-result.json) distinguishes the actual tested source.


## Passing committed full acceptance

`~/.genos-codex/fulltest` (`cargo xtask test`) passed, exit 0, on clean
`c210c73324b8ec745d85e46550d48b65df092996`. The tree stayed clean through
completion. [Full output](full-test.txt) is SHA-256 pinned by the
[acceptance record](full-result.json). The wrapper reported 13,340.863 seconds
including a 9,799-second machine-lock wait; this is an execution record, not
a performance measurement. The [manifest index](full-manifest-index.json)
retains generated paths/statuses/hashes, including aggregate records. It does
not preserve unrelated raw artifacts or count independent cases by itself.

The unchanged full gate passed source review/F7 checks, 763 kernel tests,
16 growth-provider tests, 65 shell tests, 138 xtask tests, eight importer tests,
ten validation boot phases, SDK/memory/rollback, all 188 CPU mapping-access
cases, normal debug/release and recovery, session and transfer failures, all
ten scripting cases, both pipeline modes, console modes, all four power cases,
the final console workflow and the VirtIO/HVM matrix. No test, fixture, timing
budget, linker limit or compiler setting was weakened or skipped.

Retained native witnesses, all matching the tested commit and reference
`genos-q35-tcg-v4` (QEMU 11.1.2, Rust 1.97.0, x86_64 TCG on Darwin ARM):

- [Release manifest](release/manifest.txt), [serial](release/serial.txt) and
  [QEMU stderr](release/qemu.txt): three A and three AAAA fixture replies;
  ordered positive, wrong-ID, silent and recovery assertions passed. These
  are direct AAAA records over IPv4 UDP, not IPv6 DNS transport.
- [No-NIC normal-debug manifest](normal-debug/manifest.txt),
  [serial](normal-debug/serial.txt) and [stderr](normal-debug/qemu.txt):
  invalid-name and unavailable-network assertions passed.
- [Fault-enabled network manifest](network/manifest.txt) and
  [serial](network/serial.txt), plus [non-fault network manifest](network-without-http/manifest.txt)
  and [serial](network-without-http/serial.txt): existing IPv4/TCP/socket/DNS
  and SLAAC/DAD/router-echo requirements passed. This is bootstrap control
  evidence, not native ICMPv6 error injection or live RA reconfiguration.

All four N2 items remain Partial. IPv6 userspace UDP/TCP endpoints, IPv6 DNS
transport/configuration and RDNSS, general routing/source selection and neighbor
resolution/cache, randomized NUD, on-link prefix routes/renumbering, remaining
ICMPv6/error rate limiting/PMTU, native single-family/application/live-RA
qualification, opaque/temporary identifiers, DHCPv6/multi-router profiles and
physical-network validation remain open as listed in the criterion map.
Only docs/evidence follow the tested commit. Regenerable worktree `target/`
and `build/` output is removed after retaining the records above.
