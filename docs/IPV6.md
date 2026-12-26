# IPv6 host foundation

GenOS 0.55 starts Stage 5.5 with a bounded IPv6 host control path. Native QEMU tests prove a global/ULA address derived from an advertised prefix, duplicate-address detection (DAD) for both link-local and global addresses, and an ICMPv6 echo to the discovered router over modern VirtIO. No guest IPv6 address, router IPv6 address, or prefix is hard-coded.

ABI 19 now includes optional UDP6 sockets and a native DNS6 application.
Host tests and freestanding builds cover this extension. Guest runs remain
pending. Earlier guest results below cover the revisions named there.

## Ownership and timing

`kernel::ipv6::Host` owns bounded configuration state and creates at most one control frame per poll. It allocates no heap memory and accesses no hardware. `NetworkStack` handles transmission and routes IPv6 frames before the existing IPv4 consumers can discard them. `RuntimeCoordinator` advances control timers using the hardware 100 Hz clock, including during boot probes that use synthetic scheduler ticks for other work.

The interface performs one DAD solicitation with a default one-second wait for each tentative address, then up to three router solicitations four seconds apart. Global DAD adopts the advertised retransmission interval. A conflict leaves the interface in `Duplicate` with no usable route or global address. Router and address leases use separate saturating monotonic deadlines; expiration restarts bounded solicitation without discarding the other valid lease. Discovery failure is bounded and cannot block the serial terminal. Bootstrap starts after device discovery, before DHCP. Failed DHCP or IPv4 echo no longer disables IPv6. When IPv4 is unavailable, each coordinator control tick services at most one received frame; otherwise the existing shared IPv4 pumps route IPv6 frames to the same host. `network_config` continues to report IPv4 only.

## Address identifier and privacy policy

The network owner draws separate link-local and SLAAC identifiers from the
kernel entropy service. It clears the low two bits of the first octet and
rejects an all-zero suffix. The link-local identifier lasts for this interface
instance. PIO renewals keep the address. A new prefix gets another identifier.
After one hour of use, a preferred global address rotates on an idle poll
with enough preferred lifetime left for DAD. The host retires the old address
before DAD and cannot start global work during this gap. An active exchange
defers rotation. A failed draw retains the old address and delays the next
rotation attempt by one minute. A failed draw for a new prefix rejects that RA.

The boot log reports `IPV6_IID_RANDOMIZED` or `IPV6_IID_EUI64`. If no usable
initial draw is available, the VM retains the MAC-derived modified EUI-64
profile for this boot. This exposes the MAC-derived identifier across prefixes
and reboots. The deterministic constructor remains available for tests. Neither
profile promises unlinkability. There is no persistent per-network secret,
simultaneous temporary and stable address set or administrator privacy switch.
A DAD conflict still enters terminal `Duplicate` until reinitialization.

## Single-router reachability and expiry

The RA's source link-layer option creates one resolved STALE entry. The first
router echo, UDP transmission or echo reply through that MAC enters DELAY for
500 ticks (five seconds). Idle STALE entries emit no probes. DELAY then enters
PROBE and sends at most three unicast NS packets, by default 100 ticks apart,
using the usable link-local source, hop limit 255 and a source-MAC option.
Poll still emits at most one frame; delayed calls never burst missed probes.
Short output buffers consume no probe attempts. A checksum-valid solicited NA
for the known router, addressed to a usable local address, makes it REACHABLE
for a base interval of 3,000 ticks; expiry makes it STALE again. Unsolicited same-MAC NAs, ordinary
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
DELAY stays five seconds. With entropy, each confirmation draws a duration
between half and one and a half times the base, rounded inward to ticks.
Without a draw, the base applies.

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
retains its still-valid prefix. One subsequent autonomous /64 can wait for
expiry, then undergoes DAD if its own lease is still valid. There is no
overlap. Up to four on-link /64 routes have separate deadlines. The L bit
updates a route and the A bit controls address assignment. Zero valid lifetime
withdraws the indicated route immediately. A full table retains live routes.
Each RA admits at most one supported PIO. NS learning, multi-router selection
and Redirect remain open.

[ADR-0019](adr/0019-single-router-ipv6-reachability.md) records the decision.

## Validation policy

- Ethernet II IPv6 frames are bounded to 1,518 bytes. Version, nonzero hop limit, payload length, source address class, destination, and truncation are checked before access.
- At most one Hop-by-Hop header followed by one Destination Options header is accepted, with padding options only. Duplicate or reordered extension headers, unknown options, fragmentation (including atomic fragments), routing headers, AH/ESP, and jumbograms fail closed. Unsupported features are discarded, not interpreted as transport bytes.
- ICMPv6, UDP, and TCP checksum helpers use the IPv6 pseudo-header. UDP checksum omission is rejected. The bounded kernel UDP path below uses this validator; TCP transport remains IPv4-only.
- Router advertisements must be checksum-valid, have hop limit 255 and code zero, originate from a link-local router, and target the interface's link-local address or all nodes. All option lengths are checked, including unknown options. A source link-layer option must match the Ethernet source; a new router requires it. Address creation requires a /64 prefix with the autonomous flag, positive valid lifetime, and preferred lifetime no greater than valid lifetime. Preferred lifetime zero creates a deprecated address. Other routers cannot replace a live default router in this profile.
- An advertised MTU below 1,280 is ignored. Otherwise it is bounded to the 1,500-byte Ethernet MTU; the default is 1,280. Echo packets stay below the minimum MTU. The bounded path estimate is described below.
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
single-interface policy, not a full address-selection implementation. The immediate `start_udp` API retains its router-only policy.
The socket path uses `start_socket_udp` to resolve link-local and advertised
on-link peers even without a default router. This includes the reference VM's
legacy `fec0::/64` on-link addresses. Four resolved peers expire after their
reachability intervals. A full cache refuses a new peer. A miss sends at most
three multicast solicitations at the advertised retransmission interval.
Only a solicited NA from the exact peer to the requesting address with a
matching target link-layer option completes resolution. An overriding MAC
change fails pinned work. Peers resolve again after cache expiry. Only the
default router has the full STALE, DELAY and PROBE sequence.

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

[ADR-0029](adr/0029-ipv6-udp.md) extends the
[original exchange contract](adr/0017-bounded-ipv6-udp-exchanges.md).
Open UDP6 protocol 6, then use connect6 (call 73) with a typed socket
handle. Send and receive one 1–128 byte exchange at a time. Read shutdown
ends the exchange and disables further sends. Socket closure, owner exit and
stale requests invalidate completion authority. The shared transport admits
one active request. There is no IPv6 listener, dual bind or TCP application.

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
An exact Packet Too Big can lower one cached path estimate for ten minutes,
keyed by local address, destination and next-hop MAC. Reports below 1,280
cannot lower the estimate. The outgoing UDP size check uses the lower of
the link and cached limits. Requests fit in 176 IPv6 bytes, so these tests
exercise synthetic feedback only. Large-packet discovery, fragmentation,
repacketization and retry at a smaller size remain open.

Valid UDP to a closed local port can produce Destination Unreachable code 4
at most once per second per host. A quote includes the invoking IPv6 header
and up to the 1,280-byte outer packet limit, excluding Ethernet padding.
The host suppresses invalid sources, nonlocal destinations, zero ports and
off-link traffic arriving outside the configured return path.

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
execution evidence is recorded separately below.

Run `dns6 example.com` for AAAA or `dns6 a:example.com` for A over UDP6.
The native program prints the result in hexadecimal network byte order.
It uses the first server in a validated RDNSS option on port 53 by default.
An explicit endpoint takes 32 lowercase hex digits and a decimal port, for
example `dns6 genos.test@fec00000000000000000000000000002:18082`.
The complete native argument is limited to 64 bytes. Missing configuration
or lookup failure returns status 2. RDNSS withdrawal and expiry affect new
connections. CNAME chasing, EDNS and DNS over TCP remain open.

Guest run pending. `cargo xtask test-release` adds native AAAA, wrong-ID,
silence and A recovery checks with a separate ordered IPv6 loopback witness
and no-NIC refusal. `cargo xtask test` includes socket authority checks.
`python3 tools/test_irq_cancellation.py` includes UDP6 in the two IRQ phases.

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
| N2.1 IPv6 Ring 3 socket ABI, UDP/TCP apps, dual bind/connect and general address selection | [ ] Connected UDP6 has host tests. Guest evidence, TCP and dual bind remain open. |
| N2.1 A/AAAA DNS codec and owned lookup API | [x] Retained shell host tests cover both records and parser/transport cleanup; this does not prove a native AAAA query. |
| N2.1 native AAAA over owned IPv4 UDP | [x] Clean `c210c73` [release manifest](evidence/n2-icmp-dns/release/manifest.txt) records three A and three AAAA fixture replies; [serial](evidence/n2-icmp-dns/release/serial.txt) retains ordered success, wrong-ID, silence and recovery. [No-NIC debug](evidence/n2-icmp-dns/normal-debug/manifest.txt) also passed. |
| N2.1 IPv6-only DNS configuration | [ ] DNS6 and a single RDNSS lease have host tests. Native execution remains open. |
| N2.2 SLAAC/DAD/router echo | [x] Native serial/manifests above; current host DAD/conflict regressions are retained. |
| N2.2 single resolved router NUD and malformed extension/fragment discard policy | [x] Retained `neighbor_tests` exercise probe exhaustion, NA validation, exact expiry, MAC flags, padding order and all fragment forms; broader extension support remains open. |
| N2.2 live known-router RA renew/withdraw, advertised timers and independent address/default-router leases | [x] Retained `live_ra_*`, `zero_router_*`, `initial_*`, `address_expiry_*`, `unauthenticated_prefix_*`, `advertised_timers_*`, `renewal_at_*`, `malformed_live_ra_*` and `address_capacity_*` tests; native live-RA proof remains open. |
| N2.2 general neighbor resolution/cache, randomized NUD timers, independent on-link prefix routes and full declared-node conformance | [ ] Bounded peer and route caches and timer jitter have host tests. Multiple routers, MLD and Redirect remain open. |
| N2.2 incoming ICMPv6 errors for the bounded UDP owner | [x] Four `udp_icmp_errors_*` regressions in [retained host output](evidence/n2-icmp-dns/ipv6-host.txt) cover supported types/codes, exact quotes, every truncation, malformed/foreign input, link-local/global delivery and token cleanup. |
| N2.2 remaining ICMPv6 errors/rate limiting and PMTU | [ ] Rate-limited UDP port errors and one path estimate have host tests. Other protocols, partial quotes and general PMTU remain open. |
| N2.3 in-memory IPv4-only/IPv6-only/dual setup, expiry/conflict/cancel/exhaustion/recovery and IPv4 preservation | [x] Retained kernel tests, including `network_transport::network::ipv6_tests::live_ra_withdrawal_and_recovery_preserve_ipv4_and_exact_udp_ownership`. |
| N2.3 native IPv4-only/IPv6-only/dual application, expiry/conflict/recovery matrix | [ ] Baseline native dual-stack control evidence does not cover this criterion; native UDP6 runs remain pending. |
| N2.4 published identifier/privacy limitations and deterministic identity regressions | [x] Policy above; retained `mac_derived_identifiers_*` and DAD/conflict tests prove stable identifiers and terminal conflict behavior. |
| N2.4 opaque/temporary identifiers, entropy-backed rotation/persistence, DHCPv6/RDNSS and multi-router profiles | [ ] Host tests cover random IDs, rotation and RDNSS. Persistence, DHCPv6 and multiple routers remain open. |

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

Still open are native single-family, application and live-RA qualification,
IPv6 TCP, dual bind, broader source selection, overlapping renumbering,
multiple routers, MLD, DHCPv6, full peer NUD, general PMTU, additional
ICMPv6 errors and physical-network validation.
