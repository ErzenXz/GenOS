# IPv6 host foundation

GenOS 0.55 starts Stage 5.5 with a bounded IPv6 host control path. Native QEMU tests prove a global/ULA address derived from an advertised prefix, duplicate-address detection (DAD) for both link-local and global addresses, and an ICMPv6 echo to the discovered router over modern VirtIO. No guest IPv6 address, router IPv6 address, or prefix is hard-coded.

The production socket ABI remains IPv4-only. A subsequent N2.1/N2.3 bounded
slice adds kernel-owned UDP transactions, source selection, initialization
independent of IPv4 success, and a userspace A/AAAA DNS codec. IPv6 userspace
UDP/TCP applications, live AAAA resolution and a native IPv6-only boot gate
remain open. This is not a complete dual-stack application platform.

## Ownership and timing

`kernel::ipv6::Host` owns bounded configuration state and creates at most one control frame per poll. It allocates no heap memory and accesses no hardware. `NetworkStack` handles transmission and routes IPv6 frames before the existing IPv4 consumers can discard them. `RuntimeCoordinator` advances control timers using the hardware 100 Hz clock, including during boot probes that use synthetic scheduler ticks for other work.

The interface performs one DAD solicitation with a one-second wait for each tentative address, then up to three router solicitations four seconds apart. A conflict leaves the interface in `Duplicate` with no usable route. Router and address lifetimes use saturating monotonic deadlines; expiration clears the route and restarts solicitation. Discovery failure is bounded and cannot block the serial terminal. Bootstrap starts after device discovery, before DHCP. Failed DHCP or IPv4 echo no longer disables IPv6. When IPv4 is unavailable, each coordinator control tick services at most one received frame; otherwise the existing shared IPv4 pumps route IPv6 frames to the same host. `network_config` continues to report IPv4 only.

Link-local addresses and the interface half of SLAAC addresses use modified EUI-64 derived from the NIC MAC. This deterministic VM policy exposes a stable interface identifier; privacy addresses and randomized interface identifiers require the later entropy/privacy work.

## Validation policy

- Ethernet II IPv6 frames are bounded to 1,518 bytes. Version, nonzero hop limit, payload length, source address class, destination, and truncation are checked before access.
- At most one Hop-by-Hop header followed by one Destination Options header is accepted, with padding options only. Duplicate or reordered extension headers, unknown options, fragmentation (including atomic fragments), routing headers, AH/ESP, and jumbograms fail closed. Unsupported features are discarded, not interpreted as transport bytes.
- ICMPv6, UDP, and TCP checksum helpers use the IPv6 pseudo-header. UDP checksum omission is rejected. The bounded kernel UDP path below uses this validator; IPv6 userspace sockets and TCP transport are not implemented.
- Router advertisements must be checksum-valid, have hop limit 255 and code zero, originate from a link-local router, and target this interface or all nodes. All option lengths are checked, including unknown options. A source link-layer option must match the Ethernet source. The bootstrap requires a /64 prefix with both autonomous and on-link flags, positive valid/preferred lifetimes, and preferred lifetime no greater than valid lifetime.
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

## DNS records

The shell's host-testable `dns` module builds A or AAAA queries for `example.com`
and returns direct IN-class address answers only after validating the transaction,
echoed question, matching owner/type, compression bounds and every declared
record. Input is bounded to 512 bytes, 32 records and 128 name traversal steps;
expanded names are bounded to 255 bytes. Short query output buffers are unchanged.
The existing Ring 3 A probes use this shared code and retain their wire query.
AAAA is a record codec with host evidence, not a live resolver probe or an
IPv6-only DNS configuration mechanism. CNAME chasing, configurable names,
RDNSS, EDNS queries and DNS-over-TCP fallback remain open.

## Evidence and remaining work

`cargo test -p kernel --lib` exercises actual wire bytes: every RA truncation, checksum corruption, malformed options/extensions, invalid hop limits and lifetimes, duplicate addresses, invalid multicast advertisements, neighbor replies, exact echo matching, expiration, mandatory UDP checksums, and output bounds.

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
UDP/TCP socket addressing and demultiplexing, live DNS AAAA and RDNSS, dual-stack
bind/connect policy, broader source selection, route renewal and multi-router
selection while a route is live, neighbor cache/reachability state, MLD, DHCPv6,
privacy addresses, comprehensive ICMPv6 error handling, PMTU, and physical-network
validation. TLS 1.3 and authenticated application traffic belong to Stage 6.
