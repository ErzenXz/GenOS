# IPv6 host foundation

GenOS 0.55 starts Stage 5.5 with a bounded IPv6 host control path. Native QEMU tests prove a global/ULA address derived from an advertised prefix, duplicate-address detection (DAD) for both link-local and global addresses, and an ICMPv6 echo to the discovered router over modern VirtIO. No guest IPv6 address, router IPv6 address, or prefix is hard-coded.

The production socket ABI remains IPv4-only. A subsequent N2.1/N2.3 bounded
slice adds kernel-owned UDP transactions, source selection, initialization
independent of IPv4 success, and a userspace A/AAAA DNS codec. IPv6 userspace
UDP/TCP applications, live AAAA resolution and a native IPv6-only boot gate
remain open. This is not a complete dual-stack application platform.

## Ownership and timing

`kernel::ipv6::Host` owns bounded configuration state and creates at most one control frame per poll. It allocates no heap memory and accesses no hardware. `NetworkStack` handles transmission and routes IPv6 frames before the existing IPv4 consumers can discard them. `RuntimeCoordinator` advances control timers using the hardware 100 Hz clock, including during boot probes that use synthetic scheduler ticks for other work.

The interface performs one DAD solicitation with a default one-second wait for each tentative address, then up to three router solicitations four seconds apart. Global DAD adopts the advertised retransmission interval. A conflict leaves the interface in `Duplicate` with no usable route or global address. Router and address leases use separate saturating monotonic deadlines; expiration restarts bounded solicitation without discarding the other valid lease. Discovery failure is bounded and cannot block the serial terminal. Bootstrap starts after device discovery, before DHCP. Failed DHCP or IPv4 echo no longer disables IPv6. When IPv4 is unavailable, each coordinator control tick services at most one received frame; otherwise the existing shared IPv4 pumps route IPv6 frames to the same host. `network_config` continues to report IPv4 only.

## Address identifier and privacy policy

The current experimental profile is one Ethernet interface, one resolved router,
one /64 autonomous/on-link prefix and one global/ULA address in the reference VM.
It is a bounded implementation profile, not a complete RFC 8504 IPv6 node.
Networks requiring general on-link peers, MLD, DHCPv6, RDNSS or multiple routers
are outside this profile. There is no administrator-selectable privacy mode.

Link-local addresses and the interface half of SLAAC addresses use modified
EUI-64 derived from the NIC MAC: toggle the universal/local bit and insert
`ff:fe`. The identifier is stable across prefixes, interface restarts and reboots
with the same MAC. It exposes MAC-derived identity and enables correlation;
GenOS offers no address unlinkability or identifier secrecy. DAD checks both
addresses but does not authenticate them. A conflict enters terminal `Duplicate`
state, clears the route/neighbor and sends no further DAD/RS traffic until the
host is reinitialized; it does not choose another identifier automatically.

Opaque stable identifiers and temporary/privacy addresses remain unimplemented,
including entropy integration, per-network secrets, rotation, persistence and
multi-address source selection. The current deterministic policy is not the
opaque-identifier recommendation in [RFC 8064](https://www.rfc-editor.org/rfc/rfc8064).
It remains explicit for repeatable VM fixtures; it is not a privacy policy for
general network deployment. Changing the MAC changes the identifier on the next
host initialization and requires DAD again.

## Single-router reachability and expiry

The RA's source link-layer option creates one resolved STALE entry. The first
router echo, UDP transmission or echo reply through that MAC enters DELAY for
500 ticks (five seconds). Idle STALE entries emit no probes. DELAY then enters
PROBE and sends at most three unicast NS packets, by default 100 ticks apart,
using the usable link-local source, hop limit 255 and a source-MAC option.
Poll still emits at most one frame; delayed calls never burst missed probes.
Short output buffers consume no probe attempts. A checksum-valid solicited NA
for the known router, addressed to a usable local address, makes it REACHABLE
for a default 3,000 ticks; expiry makes it STALE again. Unsolicited same-MAC NAs, ordinary
UDP, echo traffic and RAs do not confirm forward reachability.

NA hop limit/code/length, target/source/destination and all option extents are
validated before mutation. A supplied target-MAC option must be unique and
match the Ethernet source; omission requires the existing MAC. A differing MAC
without Override changes REACHABLE to STALE but does not replace the entry.
Override permits replacement; an unsolicited replacement remains STALE.
Removing the Router flag removes the default route. Pending UDP pins the exact
next-hop MAC and fails on replacement or route loss; its result remains owned
by the original token until consumed/canceled. ND remains unauthenticated.

At the deadline after the third unanswered probe the entry and default route
are discarded, pending UDP fails and bounded router solicitation restarts.
Late NAs cannot resurrect the entry. Full poll, validated receive and new UDP
admission check expiry; read-only source selection rejects an exhausted entry
at that exact deadline. Address/router expiry also applies during global DAD
and before NS/echo receive replies, even if receive precedes poll. For this
slice router expiry, withdrawal, Router-bit loss or failed NUD retains an
independently valid address. Address expiry retains the router/NUD entry and
link-local UDP, while failing global UDP. NS/echo replies remain possible for
valid local addresses without a default route; tentative/expired addresses
never answer. Router loss during global DAD does not cancel address DAD.

Nonzero advertised ReachableTime (up to 3,600,000 ms) and RetransTimer replace
the defaults for subsequent confirmations/probes and DAD. Milliseconds round up
to the 100 Hz tick; zero preserves the previous setting and excessive
ReachableTime is ignored. Existing deadlines are not reset by an advertisement.
DELAY stays five seconds. ReachableTime randomization remains unimplemented.

Checksum-valid advertisements from the current router renew its lifetime while
configured. Router-only refreshes may omit PIO/SLLA/MTU; absent settings retain
their values, and omitted SLLA requires the known Ethernet source. An explicit
MAC change replaces the entry with STALE and fails UDP pinned to the old MAC.
RAs do not confirm reachability. The entire options list is validated before
updates; duplicate SLLA/MTU or multiple supported PIOs reject the update.
Zero router lifetime withdraws only the default route. Bounded RS exhaustion
still permits a later valid RA to recover. An address with completed DAD does
not repeat DAD on router recovery; newly acquired addresses always do.

Matching PIOs renew the address independently. Preferred lifetime zero
immediately deprecates it, preventing new global UDP and the bootstrap echo.
Unauthenticated valid-lifetime reductions obey the two-hour rule in
[RFC 4862 section 5.5.3(e)](https://www.rfc-editor.org/rfc/rfc4862.html#section-5.5.3);
`0xffffffff` represents an infinite address lifetime. A valid PIO can configure
an address and complete DAD even with router lifetime zero. One address slot
retains its still-valid prefix when another is advertised; after expiry the
replacement requires DAD. Overlapping renumbering, independent on-link prefix
routes, general neighbor resolution/cache, NS cache updates, multi-router
selection and Redirect handling remain open.
[ADR-0019](adr/0019-single-router-ipv6-reachability.md) records the decision.

## Validation policy

- Ethernet II IPv6 frames are bounded to 1,518 bytes. Version, nonzero hop limit, payload length, source address class, destination, and truncation are checked before access.
- At most one Hop-by-Hop header followed by one Destination Options header is accepted, with padding options only. Duplicate or reordered extension headers, unknown options, fragmentation (including atomic fragments), routing headers, AH/ESP, and jumbograms fail closed. Unsupported features are discarded, not interpreted as transport bytes.
- ICMPv6, UDP, and TCP checksum helpers use the IPv6 pseudo-header. UDP checksum omission is rejected. The bounded kernel UDP path below uses this validator; IPv6 userspace sockets and TCP transport are not implemented.
- Router advertisements must be checksum-valid, have hop limit 255 and code zero, originate from a link-local router, and target the interface's link-local address or all nodes. All option lengths are checked, including unknown options. A source link-layer option must match the Ethernet source; a new router requires it. Address creation requires a /64 prefix with both autonomous and on-link flags, positive valid lifetime, and preferred lifetime no greater than valid lifetime. Preferred lifetime zero creates a deprecated address. Other routers cannot replace a live default router in this profile.
- An advertised MTU below 1,280 is ignored. Otherwise it is bounded to the 1,500-byte Ethernet MTU; the default is 1,280. Echo packets stay below the minimum MTU. There is no general path-MTU cache or Packet Too Big recovery yet.
- Neighbor solicitations and advertisements require correct hop limit, code, target class, lengths, link-layer options, and destination. DAD solicitations cannot include a source link-layer option. A solicited advertisement addressed to multicast is rejected.
- Neighbor solicitations for usable local addresses receive checksum-valid advertisements. A router echo reply must match its source, destination, identifier, sequence, and exact payload before the success marker is emitted. Bounded unicast echo requests can be answered without userspace involvement.

The implementation follows the relevant bounded parts of [IPv6](https://www.rfc-editor.org/rfc/rfc8200.html), [Neighbor Discovery](https://www.rfc-editor.org/rfc/rfc4861.html), [SLAAC](https://www.rfc-editor.org/rfc/rfc4862.html), and [ICMPv6](https://www.rfc-editor.org/rfc/rfc4443.html). It does not claim complete conformance to those standards. Neighbor Discovery remains unauthenticated on the local link; a valid advertisement is network configuration, not trusted identity or application authority.

## Bounded UDP and source selection

`Host::start_udp` admits one kernel-owned transaction using an IPv6 address and
port (`UdpEndpoint`). It copies zero to 128 request bytes into fixed storage;
an occupied slot returns `Busy`. `Host::poll` emits at most one frame per call,
with control traffic preceding UDP. UDP permits three transmissions with 25-tick
deadlines. A response at or after the final deadline fails even if receive runs
before the next poll. Short output buffers leave work pending without consuming
an attempt. Frames remain below the minimum IPv6 MTU.

The host chooses its DAD-completed link-local source for link-local destinations,
or its preferred SLAAC source for GUA/ULA destinations. Tentative, duplicate,
expired and deprecated global addresses cannot start new global exchanges.
Deprecation alone does not cancel already admitted work. This is a conservative
single-interface policy, not a full address-selection implementation. With no
general neighbor cache, transport supports only the discovered router's
link-local address and off-link GUA/ULA destinations through its MAC. Other
link-local/on-link peers, multicast, loopback and IPv4-mapped addresses are refused.

Receive validates the Ethernet destination/source, IPv6 addresses, both ports,
UDP length and mandatory checksum before copying a response. Responses over
128 bytes fail the transaction instead of truncating it. A completion is retained
until `udp_progress` consumes its exact opaque `UdpRequest`; `cancel_udp` releases
only that token's slot. Retired tokens cannot consume or cancel newer work.
Ephemeral ports 49152–65535 are assigned once per `Host` lifetime, including
canceled requests, so delayed datagrams cannot match a later transaction.
Exhaustion returns `Capacity` without wrapping. Route/address loss or device
transmit failure retires pending work on the next full control poll. Terminal
results still require consumption or cancellation before another admission.

This API resides inside the existing network owner and frame-device path. It
does not grant Ring 3 a socket, implement bind/listen, or provide general UDP
service. [ADR-0017](adr/0017-bounded-ipv6-udp-exchanges.md) records the boundary.

## ICMPv6 errors for bounded UDP

The receive path delivers Destination Unreachable (type 1, codes 0–6), Packet
Too Big (type 2, code 0), Time Exceeded (type 3, codes 0–1), and Parameter
Problem (type 4, codes 0–2) as the existing terminal `UdpProgress::Failed`.
It requires a previously transmitted, still-live exchange, its exact local
IPv6 destination and pinned Ethernet next hop, plus a complete quoted original
IPv6/UDP datagram. Payload length, next header, addresses, UDP ports, length,
checksum and every request payload byte must match. Quoted traffic class,
flow label and hop limit may change en route. An intermediate router may be
the error's IPv6 source. Unspecified/multicast sources, unsupported types/codes,
partial or extended quotes and invalid outer checksums are discarded. Parameter
Problem pointers must refer inside the original packet; Packet Too Big requires
a nonzero advertised MTU.

A matching error retains the failed result for its original token; it cannot
replace a completed result or affect a later request using another ephemeral
port. Route and timeout expiry still apply before delivery. Errors remain
unauthenticated, and this matching policy does not establish peer identity.
Packet Too Big is only conservative failure notification: it does not alter a
path-MTU estimate, fragment, repacketize or retry using another size. The fixed
UDP request is at most 176 IPv6 bytes, below the IPv6 minimum MTU. Synthetic
Packet Too Big tests establish matching/ownership only, not PMTU behavior.
No outbound ICMPv6 errors or error rate limiter is implemented in this slice.
See [RFC 4443](https://www.rfc-editor.org/rfc/rfc4443.html) and the separate
[PMTU requirements](https://www.rfc-editor.org/rfc/rfc8201.html).

## DNS records

The shell's host-testable `dns` module builds A or AAAA queries for bounded hostnames
and returns direct IN-class address answers only after validating the transaction,
echoed question, matching owner/type, compression bounds and every declared
record. Input is bounded to 512 bytes, 32 records and 128 name traversal steps;
expanded names are bounded to 255 bytes. Short query output buffers are unchanged.
The existing Ring 3 A probes use this shared code and retain their wire query.
`dns [--aaaa] NAME [SERVER_IPV4 PORT]` selects direct A or AAAA answers over an
owned IPv4 UDP socket; without an explicit server, DHCP supplies the IPv4
resolver. AAAA output uses eight lowercase four-digit hex groups. Both record
types close acquired sockets on success, send/receive/wait failure, malformed
response and timeout. The native harness now requires separate A/AAAA fixture
wire counts and ordered positive/wrong-ID/silent/recovery commands; current
execution evidence is recorded separately below. IPv6-only DNS configuration
is still missing. CNAME
chasing, IPv6 DNS servers, RDNSS, EDNS queries and DNS-over-TCP fallback remain open.

## Evidence and remaining work

### N2 acceptance checklist and retained evidence map

Each checked row describes only its bounded criterion, not the whole N2 item.
[Earlier RA host outputs and passing full acceptance](evidence/n2-router/README.md)
retain those regressions and native dual-stack
[network serial](evidence/n2-router/network/serial.txt) and
[manifest](evidence/n2-router/network/manifest.txt) on clean `6fb86b3`.
The [ICMPv6/AAAA continuation](evidence/n2-icmp-dns/README.md) retains four new
error regressions, passing full acceptance on clean `c210c73`, and native
AAAA success/wrong-ID/silence/recovery with separate A/AAAA wire witnesses.
The historical native dual-stack
[network serial](evidence/n1-followup/full-validation/1792553908090348000/network/serial.txt)
and [manifest](evidence/n1-followup/full-validation/1792553908090348000/network/manifest.txt)
prove SLAAC/DAD/router echo on their recorded clean source/profile, not the new
RA lifecycle or IPv6 applications. Local tests do not establish remote CI.

| Criterion | Status and retained local evidence |
| --- | --- |
| N2.1 bounded kernel UDP, exact demultiplexing, cancel/timeout/port exhaustion and source selection | [x] `ipv6::tests::udp_*`, `source_selection_*` in the retained host output; production shared-pump IPv6-only/dual cases are included. |
| N2.1 IPv6 Ring 3 socket ABI, UDP/TCP apps, dual bind/connect and general address selection | [ ] No implementation/evidence; IPv4 socket ABI remains. |
| N2.1 A/AAAA DNS codec and owned lookup API | [x] Retained shell host tests cover both records and parser/transport cleanup; this does not prove a native AAAA query. |
| N2.1 native AAAA over owned IPv4 UDP | [x] Clean `c210c73` [release manifest](evidence/n2-icmp-dns/release/manifest.txt) records three A and three AAAA fixture replies; [serial](evidence/n2-icmp-dns/release/serial.txt) retains ordered success, wrong-ID, silence and recovery. [No-NIC debug](evidence/n2-icmp-dns/normal-debug/manifest.txt) also passed. |
| N2.1 IPv6-only DNS configuration | [ ] IPv6 DNS transport, servers/RDNSS and IPv6 application use remain open. |
| N2.2 SLAAC/DAD/router echo | [x] Native serial/manifests above; current host DAD/conflict regressions are retained. |
| N2.2 single resolved router NUD and malformed extension/fragment discard policy | [x] Retained `neighbor_tests` exercise probe exhaustion, NA validation, exact expiry, MAC flags, padding order and all fragment forms; broader extension support remains open. |
| N2.2 live known-router RA renew/withdraw, advertised timers and independent address/default-router leases | [x] Retained `live_ra_*`, `zero_router_*`, `initial_*`, `address_expiry_*`, `unauthenticated_prefix_*`, `advertised_timers_*`, `renewal_at_*`, `malformed_live_ra_*` and `address_capacity_*` tests; native live-RA proof remains open. |
| N2.2 general neighbor resolution/cache, randomized NUD timers, independent on-link prefix routes and full declared-node conformance | [ ] No complete implementation/evidence; multiple routers/prefixes, MLD and Redirect remain open. |
| N2.2 incoming ICMPv6 errors for the bounded UDP owner | [x] Four `udp_icmp_errors_*` regressions in [retained host output](evidence/n2-icmp-dns/ipv6-host.txt) cover supported types/codes, exact quotes, every truncation, malformed/foreign input, link-local/global delivery and token cleanup. |
| N2.2 remaining ICMPv6 errors/rate limiting and PMTU | [ ] Outbound errors/rate limiting, other protocols/codes, partial/extended quotes and general PMTU remain open. |
| N2.3 in-memory IPv4-only/IPv6-only/dual setup, expiry/conflict/cancel/exhaustion/recovery and IPv4 preservation | [x] Retained kernel tests, including `network_transport::network::ipv6_tests::live_ra_withdrawal_and_recovery_preserve_ipv4_and_exact_udp_ownership`. |
| N2.3 native IPv4-only/IPv6-only/dual application, expiry/conflict/recovery matrix | [ ] Baseline native dual-stack control evidence does not cover this criterion; application ABI is still missing. |
| N2.4 published identifier/privacy limitations and deterministic identity regressions | [x] Policy above; retained `mac_derived_identifiers_*` and DAD/conflict tests prove stable identifiers and terminal conflict behavior. |
| N2.4 opaque/temporary identifiers, entropy-backed rotation/persistence, DHCPv6/RDNSS and multi-router profiles | [ ] Unimplemented; deterministic MAC-derived identity is not privacy-address support. |

All four roadmap items remain Partial. These software gaps can be developed
under TCG; macOS/ARM is not a dependency blocking their implementation. Physical
network qualification is separately **Blocked:** no named x86_64 physical host,
NIC and controlled IPv6 peer/router test network is available in this worktree.

`cargo test -p kernel --lib` exercises actual wire bytes: every RA truncation, checksum corruption, malformed options/extensions, invalid hop limits and lifetimes, duplicate addresses, invalid multicast advertisements, neighbor replies, exact echo matching, expiration, mandatory UDP checksums, and output bounds.

The N2.2 host regressions cover all four resolved-router states, idle STALE,
exact DELAY/REACHABLE/probe deadlines, three-probe exhaustion, every short poll
buffer, late NA rejection, same/different-MAC solicited and unsolicited NAs,
Override/Router flag behavior, pending UDP ownership/cleanup, every NA truncation,
checksum-valid malformed options and wrong source/target, expiry-before-receive,
expiry during global DAD, NS/NA global conflicts, extension ordering/duplicates
and actual atomic/first/non-first/final fragment frames. These are in-memory
production-host tests; they do not establish live NUD failure/recovery on a
physical network. Targeted command: `cargo test -p kernel --lib ipv6`.

The N2.1/N2.3 host tests additionally exercise production initialization with
all DHCP retries exhausted, IPv6-only and dual-stack shared-device UDP delivery,
IPv4 UDP after IPv6 discovery exhaustion, source scope/DAD/deprecation, exact
endpoint rejection, every UDP-frame truncation, corruption, final deadline
ordering, oversized responses, busy/port exhaustion, cancellation, stale tokens,
delayed retired-port replies, transmit failure and cleanup. These are in-memory
Ethernet tests of the production host/stack, not native single-family boot proof.
`cargo test -p genos-shell --lib` covers A/AAAA queries, answers, every response
truncation, invalid lengths/names/compression, foreign questions and parser budgets.

`cargo xtask test-network` requires `IPV6_SLAAC_READY prefix=ra dad=passed` and
`IPV6_ICMP_ECHO_OK` in fault-enabled and non-fault validation boots. The latter
excludes deliberate packet fault hooks; it is not the quiet normal startup policy.
Normal builds retain the control path but suppress these development trace lines. The existing IPv4 DNS, socket, TCP, and timeout proofs remain required. Serial logs are `build/serial-network.log` and `build/serial-network-normal-run.log`.

Still open: native IPv4-only/IPv6-only application boot gates, IPv6 userspace
UDP/TCP socket addressing and demultiplexing, IPv6 DNS transport/configuration and RDNSS, dual-stack
bind/connect policy, broader source selection, native live-RA qualification,
overlapping renumbering and multi-router
selection while a route is live, general neighbor resolution/cache, randomized
NUD timers, independent on-link prefix routes, MLD, DHCPv6,
privacy addresses, ICMPv6 errors beyond the bounded incoming UDP subset, outbound
error rate limiting, PMTU, and physical-network
validation. TLS 1.3 and authenticated application traffic belong to Stage 6.
