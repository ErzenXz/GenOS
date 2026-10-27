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
writing the normal cache outside this worktree. Full committed-source acceptance
and native DNS evidence are pending.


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

The second full wrapper was queued before this size correction. It has not yet
acquired the machine lock. Its queue-entry commit must be distinguished from
the actual source commit recorded by native manifests once it executes.
