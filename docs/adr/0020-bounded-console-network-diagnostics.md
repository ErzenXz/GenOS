# ADR-0020: Bound console DNS and ICMP echo through owned sockets

- **Status:** Implemented; execution evidence is recorded in [FILE_TOOLS.md](../FILE_TOOLS.md).
- **Related roadmap:** C2 file tools and diagnostics only.

## Context and decision

The console has owned UDP/TCP sockets but its DNS query runs only at validation
startup. ABI call 0 is a constant-reply compatibility test, not a network probe.
The C2 commands need real network operations with bounded resources and cleanup.

Add protocol 3 (`IcmpEcho`) to the existing socket ABI. Connect takes an IPv4
address and the sentinel port 1; no raw IP headers or arbitrary ICMP types are
accepted. Existing per-process socket quotas, typed handles, copied requests,
owner incarnation/request identity, close/shutdown and exit cleanup apply.
The coordinator shares its one active client transport with UDP/TCP. The kernel
forms the checksum and an echo tag comprising the identifier/sequence fields.
It checks the exact peer, local destination, type/code, checksum, tag and complete
payload before delivery. Tags are never reused in a boot; admission stops after
u32 exhaustion. Each ARP and echo phase transmits at most three times with
25-tick deadlines, consumes at most one frame per poll, and clears staging on
failure or cancellation. Scheduler delays may extend wall time. Wire format is
the echo subset of [RFC 792](https://www.rfc-editor.org/rfc/rfc792.html).

`ping IPV4` sends one fixed payload and reports reply/no reply. It provides no
RTT statistics, raw packet authority, ICMP error decoding, IPv6 echo, multicast
or broadcast service. It does not establish Internet reachability or peer trust.

`dns NAME [SERVER_IPV4 PORT]` sends one A question through an owned UDP socket.
The optional numeric endpoint permits a local deterministic witness as well as
an explicit resolver. Otherwise the DHCP DNS server and port 53 apply. ASCII
labels, 128-byte packets, exact transaction/question and answer-owner validation,
32 declared resource records, bounded compression traversal and a single
200-tick application wait bound the client. The shell's 80-byte input budget is
stricter than the codec's 110-byte hostname limit. A/AAAA codecs follow the
bounded question/resource-record subset of
[RFC 1035](https://www.rfc-editor.org/rfc/rfc1035.html); the command requests A.
No CNAME following, EDNS, TCP fallback, search list, IDNA, DNSSEC or DNS cache is
provided. Wrapping per-shell IDs are not authentication or replay protection.
All paths after socket acquisition close it, cancelling outstanding work.

## Alternatives and compatibility

A synchronous boot helper would bypass process-owned transport cancellation.
A new raw-packet syscall would expose unnecessary authority. Reusing owned
socket transport keeps existing admission and cleanup interfaces intact.
No new syscall number, ABI version or on-disk format is needed. Older kernels
reject unknown protocol 3; the command reports failure. Existing UDP/TCP and
call 0 semantics are unchanged. Rollback removes the new protocol and commands;
there is no persistent state to migrate.

## Review and verification

A scoped read-only agent review checked the encoder/parser, retry and tag
budgets, exact request routing, SocketSet cleanup, ABI-page copy-out buffers,
DNS record validation and shell cleanup. It found no blocking issue. This is
source review, not independent human review or general network qualification.
Real NetworkStack/SocketSet tests drive malformed packets, timeouts, failed
transmits, cancellation, exhaustion and reuse. The shell transport seam tests
all acquired-socket exit paths. The normal guest harness adds a local UDP DNS
witness, wrong-transaction and silent replies, echo success/failure/reuse and
no-NIC refusal. Exact executed commits/artifacts belong to FILE_TOOLS.md.

## October 27 AAAA selection

`dns [--aaaa] NAME [SERVER_IPV4 PORT]` now requests either record type over the
same owned IPv4 UDP transport. Existing A syntax and DHCP resolver selection
remain. A fixed 39-byte formatter prints all 128 AAAA bits without compression.
The native fixture distinguishes A/AAAA wire replies; both families exercise
positive replies, wrong transaction IDs, silence and recovery within the existing
120-second gate. Host tests run the acquired-socket failure/cleanup matrix for
both record types. [Retained execution](../evidence/n2-icmp-dns/README.md) is
separate from implementation. This adds no IPv6 endpoint ABI, IPv6 resolver
configuration, RDNSS or DNSSEC. Rollback removes the selector/formatter without
changing stored state, socket authority or ABI version.
