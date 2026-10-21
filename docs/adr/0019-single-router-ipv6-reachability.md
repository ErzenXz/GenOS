# ADR-0019: Single-router IPv6 reachability

- **Status:** Proposed
- **Date:** 2026-10-19
- **Related roadmap gate:** N2.2/N2.4, partial

## Context

The bounded IPv6 host previously retained the RA's router MAC until route
expiry, with no reachability probes. Receive could answer for an expired global
address before the next control poll. General neighbor resolution, independent
prefix/router tables and ICMPv6 error/PMTU processing exceed this slice.

## Decision

Keep one resolved router entry, owned by `Host`, with STALE, DELAY, PROBE and
REACHABLE states. First use starts a five-second delay. Three unicast probes at
one-second intervals bound failure; solicited NAs confirm reachability for a
fixed 30 seconds. No allocation, additional packet queue or unsafe code is
introduced. Poll constructs at most one frame and commits a probe attempt only
after successful construction. Expiry applies before poll, validated receive
and new UDP admission. Exhaustion clears the entry/combined route and restarts
bounded discovery. MAC replacement invalidates transactions pinned to the old
MAC; terminal completion ownership remains with their exact request tokens.

Keep modified EUI-64 identifiers for the experimental VM and publish their
correlation/privacy implications in [IPV6.md](../IPV6.md). Opaque identifiers,
temporary addresses and entropy-backed timer randomization are future work.

## Alternatives and consequences

A general cache would require INCOMPLETE queues, eviction, on-link route
selection and additional exhaustion contracts. Keeping a static MAC would not
detect router failure before the advertised lifetime. The bounded entry adds
detectable failure while preserving explicit omissions: deterministic rather
than randomized timers, no advertised timer adoption, live RA renewal/withdrawal
or independent router/address retention. It does not establish RFC-wide node
conformance, authenticated peers, ICMPv6 errors or PMTU recovery.

## Compatibility and rollback

The socket ABI and IPv4 path do not change. Dead routers can now fail pending
IPv6 UDP before router-lifetime expiry. Reverting this change restores the
static-MAC behavior; no storage or application migration is required.

## Verification

Wire/state-machine tests cover deadlines, malformed NAs, flag/MAC transitions,
probe exhaustion, short outputs, UDP token cleanup, receive-before-poll expiry,
global DAD conflicts and extension/fragment discard policy. Run the targeted
IPv6 library tests and full `cargo xtask test` on a clean commit; retain exact
command results separately from remote integration claims. Native network
tests retain existing SLAAC/router-echo requirements; general peer and live NUD
failure qualification remain open.

## October 21 bounded RA lifecycle continuation

`Host` now owns separate `AddressLease` and default `Route` state. Router loss
retains valid local address ownership, including DAD in progress; address expiry
retains the router and link-local transport. Known-router RAs renew/withdraw
routing and refresh matching PIOs without repeating completed DAD. Parsing
validates the whole options list before mutation. Missing options preserve
settings; changed MACs create STALE entries and fail pinned UDP. Address
reductions use the unauthenticated two-hour rule, and preferred-zero addresses
cannot initiate global UDP or the bootstrap echo. Initial no-default-router
prefixes still complete DAD. Nonzero advertised timers apply to subsequent
NUD confirmations/probes and DAD, rounded upward to the 100 Hz clock.

This replaces the earlier combined-expiry/no-live-RA limitation for one address
and one resolved router. A valid different prefix cannot evict the occupied
address slot. Multiple addresses/routers, independent on-link prefix routes,
randomized ReachableTime, general address resolution, errors/PMTU and native
live-RA qualification remain open. The [criterion/evidence map](../IPV6.md#n2-acceptance-checklist-and-retained-evidence-map)
records the bounded implementation and missing N2 criteria. There is no ABI or
persistent-format migration; reverting the continuation restores combined
expiry and fixed timers. IPv4 and existing validation budgets are unchanged.
