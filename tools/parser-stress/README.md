# Production parser and socket stress harness

This standalone host crate calls `kernel`'s actual public ELF, native-image admission, IPv4, IPv6, UDP,
TCP, DHCP, ARP, checksum, TCP-classification, and socket-handle APIs through a local
path dependency. It adds no network dependencies, production allocation, or
hardware access. The host harness itself uses standard-library allocation.

```sh
cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline
cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline -- --seed 0 --iterations 100000
cargo test --manifest-path tools/parser-stress/Cargo.toml --offline
```

The default seed is `0x47454e4f53`, with 25,000 deterministic mutations. Every run
first checks all retained corpus inputs and every proper prefix of those inputs. The original corpus includes accepted ELF/network headers, overflowing
ELF offsets, truncated ELF payloads, IPv4 fragments, truncated IPv6 options,
invalid TCP offsets, and a socket lifecycle. Two native ELF fixtures exercise a
valid fixed-address image and rejection of W+X in its final load segment. Mutation operators truncate, insert,
flip bits, alter byte ranges, generate random bytes, and resize to boundary
lengths up to 65,536 bytes. Arithmetic overflow checks stay enabled in release.

The parser assertions check bounded borrowed slices, coherent load segments,
native page uniqueness, W^X, executable/data budgets and entry bounds,
transport payload lengths, accepted TCP classifier properties, and basic IPv6
constraints. Valid corpus seeds force deeper parsing than uniform random bytes
alone. The socket command target exercises creation, connection, listener setup,
queue limits, shutdown, stale and forged handles, owner isolation, incarnation
isolation, and teardown. Rejected handles must leave both owners' socket state
unchanged. Each input executes at most 64 socket commands.

Use `--target elf|native-elf|ipv4|ipv6|udp|tcp|dhcp|socket|boot-map|paths|descriptors|handles|ethernet|arp|icmp|dns|partitions|snapshots|syscalls` to focus mutation input on one target;
the deterministic initial corpus still runs for all targets. `--target all` is
the default. `--iterations` accepts 0 through 10,000,000. Seeds accept decimal
or `0x` hexadecimal values, including zero.

## Replay and regression retention

A panic or invariant failure returns status 1 and saves the exact bytes plus a
replay command under `tools/parser-stress/target/failures/`, using a distinct
filename for each failure. Argument/read errors return 2; successful runs return
0. Failures report the seed, iteration, target, and input length. Replay uses raw
bytes, not a text/hex wrapper:

```sh
cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline -- --target elf --input tools/parser-stress/corpus/elf-overflow.bin --expect reject
```

`--expect accept|reject` optionally checks parser acceptance during replay and is
included in saved replay commands for corpus-expectation failures. It requires
an explicit parser target; sockets and `all` perform invariant checks instead.

After fixing a failure, minimize and copy its input into `corpus/`, add an entry
to the corpus table in `src/main.rs`, and record the bug and expected result in
this document. Files in `target/failures/` are temporary artifacts and must be
retained by the caller before cleaning the build. Boundary fixtures preserve malformed input cases. `socket-zero-slot.bin` is a minimized
regression from seed 0: a correctly tagged handle with slot byte zero caused
`then_some(slot - 1)` to underflow before rejection. The decoder now evaluates
the subtraction only after its range check, and host tests exercise every slot
byte while preserving live socket state. The endpoint decoder had the same
pattern and received the same correction.

## Limits

This is reproducible mutation stress, **not coverage-guided fuzzing**, exhaustive
verification, a sanitizer campaign, or proof of memory safety. A separate
[coverage lane](../coverage-fuzz/README.md) reuses these assertions. The iteration
count counts mutated inputs, not discovered execution paths. Production DNS, MBR partition admission, GFS2 snapshot validation/application,
and syscall admission/typed-handle sequences now have shared host-callable
assertions. See the coverage lane for per-target scope and evidence. Socket stress covers selected public operations, not
every network-completion interleaving. F6 remains open.

The local `[workspace]` keeps this host utility separate from boot-image members.
Its lockfile contains only the harness, `kernel`, and `genos_abi`. Nested build
output is excluded by this directory's `.gitignore`.

## DHCP regressions

The public `kernel::dhcp::parse` is used by the production network stack. It
requires Ethernet BOOTREPLY hardware fields, matching transaction and OFFER/ACK
type, valid singleton recognized options and END. Router/DNS lists must contain
whole IPv4 addresses. Unknown options are bounded and skipped; overload and
concatenated duplicate options are unsupported. The existing default subnet and
first router/DNS selection remain. This is parser admission, not complete lease,
server or client-MAC authentication; the production caller also does not yet
validate BOOTP chaddr or bind the ACK server/address to the preceding OFFER. No resources are allocated or retained.

The following hand-constructed counterexamples were accepted by the old parser:

| Fixture | Invariant |
| --- | --- |
| `dhcp-missing-end.bin` | Required END must be present before acceptance |
| `dhcp-duplicate-type.bin` | Conflicting message types cannot override one another |
| `dhcp-router-tail.bin` | Address-list lengths must be a nonzero multiple of four |
| `dhcp-bad-hardware.bin` | BOOTP hardware fields must describe Ethernet and six-byte addresses |

Replay each case by substituting its filename below; every case also runs in
the deterministic corpus and kernel regression tests. `dhcp-valid.bin` is the
positive OFFER seed (`--expect accept`).

```sh
cargo test -p kernel --lib dhcp --offline
cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline -- --target dhcp --input tools/parser-stress/corpus/dhcp-missing-end.bin --expect reject
cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline -- --target dhcp --iterations 25000
```

Unit tests cover every truncated prefix, ACK, unknown options, malformed known
lengths, option overload, the exact payload cap, over-cap refusal, missing END
at budget exhaustion and reuse after rejection. The F6.2 criteria and per-target execution evidence are tracked in the
[coverage checklist](../coverage-fuzz/README.md#f62-acceptance-checklist-and-evidence-map).


The extended corpus includes explicit Ethernet/ARP/ICMP, DNS A/AAAA, MBR,
GFS2 and syscall/typed-handle cases. Every fixture and prefix runs before
mutation, with rejection, exhaustion and cleanup checks in the shared library
and its tests. The coverage lane documents
[formats, invariants and exact replay commands](../coverage-fuzz/README.md#regression-retention-and-replay).
