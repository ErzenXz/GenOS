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

Full committed-source acceptance and native DNS evidence are pending.
