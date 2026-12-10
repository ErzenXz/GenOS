# ADR-0017: Bounded kernel-owned IPv6 UDP exchanges

- **Status:** Proposed
- **Date:** 2026-10-19
- **Decision owners:** GenOS network maintainers
- **Related roadmap gate:** N2.1/N2.3, partial
- **Supersedes:** None

## Context

IPv6 control packets already traverse the production frame device, but startup
depended on successful IPv4 configuration and no IPv6 datagrams could reach a
transaction owner. Extending the Ring 3 socket ABI, ND cache and TCP together
would exceed this bounded change. This slice provides a testable kernel transport
boundary and records the remaining application work explicitly.

## Decision and invariants

The existing network owner retains one IPv6 `Host` containing at most one UDP
transaction. Admission copies at most 128 bytes and creates an opaque request
token. The source address is selected from DAD-completed, live interface state.
The known router is the only resolved next hop; unsupported local peers and
address classes are refused. UDP length, pseudo-header checksum, exact addresses,
ports and Ethernet peer are validated before any response is published.

Three transmissions use 25-tick deadlines. The final deadline applies before
receive as well as poll. Oversized replies fail instead of truncating. Completion,
failure and cancellation retain/release one exact token; another token cannot
consume the result or release the slot. There is no heap allocation or new unsafe
code. Ephemeral ports never wrap during a `Host` lifetime: after 16,384 admissions,
new work fails with `Capacity`, including after canceled operations. Delayed old
datagrams therefore cannot match a new exchange in that host instance.

Device discovery initializes IPv6 before attempting DHCP. An unavailable IPv4
route leaves one bounded receive operation per control tick to service IPv6;
otherwise the existing shared IPv4 receive pumps dispatch IPv6 frames. Hardware
interrupts do not mutate these objects. Route/address loss and transmit failure
fail pending work on the next full poll; a caller must consume or cancel its
terminal result. Global deprecation prevents new global transactions but does
not invalidate admitted work while its route/address remain valid.

## Alternatives and consequences

Keeping control-only IPv6 would retain the initialization dependency and provide
no transport regression boundary. Implementing general sockets immediately
would also require userspace authority/cleanup, neighbor lifecycle and dual-stack
bind policy. Both remain separate work. The selected transaction API uses fixed
storage and explicit exhaustion, at the cost of one concurrent exchange, a
finite lifetime port budget, no general on-link routing and no userspace access.
It supplies no authenticated peer identity: ND, UDP and DNS remain unauthenticated.

## Compatibility and rollback

ABI 18, IPv4 addressing, socket capabilities, retry budgets and existing success
markers are unchanged. The existing shell A probes use the shared bounded A/AAAA
codec; only direct answers for the fixed query name are supported. Reverting
this change restores the control-only path without a storage or ABI migration.
No remote integration or general IPv6 application support is implied.

## Verification

Host tests exercise the production initializer with exhausted DHCP, the shared
Ethernet receive pump in IPv4-only/IPv6-only/dual-stack setups, UDP endpoint and
checksum rejection, truncation, source selection, deadline ordering, route and
device loss, cancellation, slot/port exhaustion and IPv4 UDP preservation. The
shell library tests A/AAAA parsing and malformed/exhausted input. Existing native
dual-stack networking gates must continue to pass on a committed source tree.
Native AAAA lookup over IPv4 UDP has [retained evidence](../evidence/n2-icmp-dns/README.md).
Native single-family application tests, Ring 3 IPv6 sockets, TCP and IPv6 DNS
transport/configuration remain required before N2.1/N2.3 can close. See [IPv6](../IPV6.md).

## October 27 incoming error continuation

The one UDP owner now receives the bounded ICMPv6 error subset documented in
[IPv6](../IPV6.md#icmpv6-errors-for-bounded-udp). Exact complete quotes of already
transmitted requests are reconstructed and matched without allocation; errors
retain the original failed token until consumption/cancellation. No new error
ABI is added. Packet Too Big supplies only terminal failure, with no PMTU state
or packet-size recovery. Outbound errors/rate limiting and other transports
remain open. Reverting this slice restores timeout-only remote error behavior.
