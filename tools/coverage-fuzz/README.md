# Host coverage fuzzing

This lane runs the production kernel's host-callable parsers and bounded state
machines through the shared assertions in `../parser-stress/src/lib.rs`. It uses
libFuzzer's edge counters and compare tracing to select new inputs. It never
boots the VM or sends network traffic. The nineteen independently selectable targets cover every F6.2 parser/sequence
family. They reuse production admission and ownership code, including the shell
DNS client and the storage owner's shared MBR/GFS2 codec.

From the repository root:

```sh
python3 tools/test_coverage_fuzz.py --target elf --runs 10000 --seed 47454
python3 tools/test_coverage_fuzz.py --target handles --runs 10000 --seed 47454 --offline
```

The first command downloads LLVM's `llvmorg-21.1.8` libFuzzer source at the
commit and per-file SHA-256 hashes in `runtime-lock.json`, then compiles it with
the installed `clang++`. Subsequent `--offline` runs require the verified source
cache and use Cargo's locked, offline path dependencies. Instrumented Rust uses
the repository's pinned Rust 1.97 toolchain. This lane supports Darwin and
Linux hosts with Clang, an archiver, and Python 3.12 or newer.

Qualification requires clean committed source. Each run builds from its own
retained Git archive and starts with a fresh copied seed corpus, using the
recorded nonzero seed. The runtime cache admits exactly the locked files;
unexpected files and symlinks are rejected, and only locked C++ files compile.
Cache updates are serialized and each run copies its runtime archive before use.

Each unique `build/coverage-fuzz/evidence/RUN/` directory retains source archive,
runtime archive, executable, corpus, crash artifacts, logs and a manifest.
The manifest binds source/tree, compiler, runtime, executable and input identities
with hashes. Build/download failures and partial timeout logs remain retained.
A success requires nonzero coverage and exact completed-run statistics.
`--require-growth` additionally requires new corpus discoveries; the two CI
targets use this mode. Prior runs are never overwritten.

The `handles` target executes at most 64 twenty-byte commands against two
production `HandleTable<4>` owners and independent maps. It checks full/duplicate
and zero-handle refusal, exact type/rights, revocation and owner isolation.
Its [record format](../parser-stress/src/handles.rs) does not invent generation
guarantees for the caller-supplied numeric keys.

If libFuzzer saves a failing input, retain it as a regression fixture after a
fix and replay its exact bytes with:

```sh
GENOS_FUZZ_TARGET=elf build/coverage-fuzz/evidence/RUN/genos-coverage-fuzz build/coverage-fuzz/evidence/RUN/artifacts/CRASH_FILE
```

The fuzzer uses a 65,536-byte input cap. It checks in-process logic only; CPU,
DMA, actual device interrupts, cross-process isolation, and storage durability
require their separate VM and fault tests. The host syscall target exercises request admission and process-local typed
registries; CPU entry, user-copy and coordinator execution keep their separate
VM tests. Partition admission covers the supported four-entry MBR format; GPT
is not implemented. Snapshot application checks namespace publication, not
physical storage durability.

The `dhcp` target parses raw DHCP payloads for transaction `0x47454e53`, exercising
both OFFER and ACK expectations. It checks immutable input, deterministic results, address/configuration
bounds, transaction/type isolation and rejection when END is removed. The parser
accepts at most 1,472 bytes; the driver uses that same public implementation.
ACK, unsupported option overload, exhaustion and rejection/reuse are also unit
tested. See [retained DHCP cases](../parser-stress/README.md#dhcp-regressions).

```sh
python3 tools/test_coverage_fuzz.py --target dhcp --runs 10000 --seed 47454 --require-growth
```


## F6.2 acceptance checklist and evidence map

The input cap is 65,536 bytes for every callback. Protocol/format caps below
are additional limits. All targets share immutable committed-source builds,
nonzero edge-feedback statistics, fresh retained seeds and exact run counts.
The source registry is `../parser-stress/src/lib.rs`; the runner's registry and
seed coverage are checked by `../test_coverage_fuzz_harness.py`.

| Criterion / target | Production boundary and invariant | Local evidence |
| --- | --- | --- |
| [x] Boot maps / `boot-map` | ABI UEFI decoder; complete aligned, disjoint regions and runtime-memory exclusion | [boot-map](../../docs/evidence/f6.2/campaigns/boot-map/run.txt) |
| [x] ELF / `elf`, `native-elf` | ELF parser and native plan; bounded segments, unique pages, entry admission, W^X | [elf](../../docs/evidence/f6.2/campaigns/elf/run.txt), [native-elf](../../docs/evidence/f6.2/campaigns/native-elf/run.txt) |
| [x] Paths / `paths` | Path policy/VFS; canonical component bounds and failed mutation preserves namespace | [paths](../../docs/evidence/f6.2/campaigns/paths/run.txt) |
| [x] Partitions / `partitions` | `storage_format::parse_partition`; exact 512-byte MBR, supported type, first eligible extent and checked LBA end | [partitions](../../docs/evidence/f6.2/campaigns/partitions/run.txt) |
| [x] Snapshots / `snapshots` | `storage_format`; 20,480-byte GFS2 slot, checksum, ordered namespace, duplicate refusal, roundtrip, collision/full-destination atomic rollback | [snapshots](../../docs/evidence/f6.2/campaigns/snapshots/run.txt) |
| [x] Ethernet / `ethernet` | `net::parse_ethernet`; header fields and exact borrowed payload extent | [ethernet](../../docs/evidence/f6.2/campaigns/ethernet/run.txt) |
| [x] ARP / `arp` | `net::parse_arp_reply`; Ethernet/IPv4 types, hardware lengths, reply operation and exact peer IPs | [arp](../../docs/evidence/f6.2/campaigns/arp/run.txt) |
| [x] IP / `ipv4`, `ipv6` | Production frame admission; checksums, lengths, fragmentation/extension policy and bounded transport slices | [ipv4](../../docs/evidence/f6.2/campaigns/ipv4/run.txt), [ipv6](../../docs/evidence/f6.2/campaigns/ipv6/run.txt) |
| [x] ICMP / `icmp` | `net::parse_icmp_echo_reply`; reply type/code, checksum, tag and exact payload | [icmp](../../docs/evidence/f6.2/campaigns/icmp/run.txt) |
| [x] UDP / `udp` | Production length admission and payload bounds | [udp](../../docs/evidence/f6.2/campaigns/udp/run.txt) |
| [x] DHCP / `dhcp` | Production OFFER/ACK parser; 1,472-byte cap, transaction/type isolation, options and mandatory END | [dhcp](../../docs/evidence/f6.2/campaigns/dhcp/run.txt) |
| [x] DNS / `dns` | Production shell A/AAAA decoder/query writer; 512-byte/32-record/name-traversal budgets, exact question/transaction, pointer cycle refusal and atomic failed query construction | [dns](../../docs/evidence/f6.2/campaigns/dns/run.txt) |
| [x] TCP / `tcp` | Production header/classifier admission, payload bounds and wrapping handshake sequences | [tcp](../../docs/evidence/f6.2/campaigns/tcp/run.txt) |
| [x] Descriptors / `descriptors` | Production eight-entry RX batch/single-buffer TX states; exact index/length/identity, quarantine and no reuse after invalid completion | [descriptors](../../docs/evidence/f6.2/campaigns/descriptors/run.txt) |
| [x] Syscall/handle sequences / `syscalls`, `handles`, `socket` | Bounded dispatch/typed registries and sockets; independent owner/type/rights models, refusal preserves authority, exhaustion, revocation and cleanup/reuse | [syscalls](../../docs/evidence/f6.2/campaigns/syscalls/run.txt), [handles](../../docs/evidence/f6.2/campaigns/handles/run.txt), [socket](../../docs/evidence/f6.2/campaigns/socket/run.txt) |
| [x] Fixed counterexamples | Every fixed case retained with invariant and deterministic replay command | [49 fixtures / 24,797 prefixes](../../docs/evidence/f6.2/corpus-replay.txt), [boundary/cleanup tests](../../docs/evidence/f6.2/parser-tests.txt); replay commands below |

`snapshots` tests both the original zero-padded input and a checksum-repaired
copy. The latter exposes structural admission to mutation without requiring a
32-bit checksum collision; raw checksum rejection is still tested. A compact
snapshot fixture represents its exact bytes followed by zero padding to the
slot size. Parser booleans are target-specific: `paths` reports valid UTF-8
whose policy assertions ran, and state-sequence targets report assertion
completion, including expected rejection.

`syscalls` consumes at most 64 complete 60-byte commands; `handles` at most 64
20-byte commands, sockets 64 four-byte commands and TX 64 five-byte commands.
No input-controlled allocation reaches kernel/device memory. The syscall record
and independent admission-oracle scope are documented in
[`syscalls.rs`](../parser-stress/src/syscalls.rs).

## Regression retention and replay

Every raw corpus fixture is tracked in `../parser-stress/corpus/`; the
corpus table in `../parser-stress/src/main.rs` fixes its expected result and
replays every prefix. In addition to the existing
[DHCP and socket counterexamples](../parser-stress/README.md), this slice retains:

| Fixtures (all `.bin`) | Invariant |
| --- | --- |
| `icmp-bad-code`, `icmp-bad-checksum` | Both production ICMP receive paths require zero code and valid checksum; the synchronous path previously admitted nonzero code |
| `arp-wrong-operation` | Requests cannot satisfy reply admission |
| `dns-pointer-cycle`, `dns-record-exhaustion`, `dns-payload-exhaustion`, `dns-trailing-record` | Bounded complete DNS traversal and declared record sections |
| `partitions-overflow`, `partitions-too-small`, `partitions-bad-signature` | Extent arithmetic, two-slot space and MBR signature |
| `snapshots-duplicate`, `snapshots-missing-parent`, `snapshots-partial-entry`, `snapshots-outside-user`, `snapshots-directory-payload` | Complete ordered persistent namespace; no duplicate/foreign/partial authority or directory data |
| `syscalls-sequence`, `handles-sequence`, `socket-zero-slot` | Argument admission, type/rights/owner isolation, full/duplicate/zero refusal, revocation, slot-zero underflow regression and cleanup |

The DNS, MBR and GFS2 cases are boundary fixtures for existing rejection rules;
only the synchronous ICMP code check changes production admission in this slice.
The exported GFS2 entry decoder additionally rejects overflowing caller offsets
before indexing; unit tests retain `usize::MAX` and oversize `used` cases.

Replay any fixture with its matching target (use `--expect reject` only for a
parser rejection fixture):

```sh
cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline -- --target icmp --input tools/parser-stress/corpus/icmp-bad-code.bin --expect reject
cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline -- --target snapshots --input tools/parser-stress/corpus/snapshots-duplicate.bin --expect reject
cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline -- --target syscalls --input tools/parser-stress/corpus/syscalls-sequence.bin
cargo test -p kernel --lib storage_format --offline
```

Full retained-corpus/prefix replay and target boundary/cleanup tests:

```sh
cargo test --manifest-path tools/parser-stress/Cargo.toml --offline --locked
python3 -m unittest discover -s tools -p 'test_coverage_fuzz_*.py'
```

This checklist records local implementation evidence only. Campaign lengths are
bounded smoke tests, not exhaustive exploration or whole-kernel safety claims.

## Compact retained evidence

After all nineteen targets run on one clean commit with 10,000 inputs, seed
47454 and `--require-growth`, retain their evidence before removing build output:

```sh
python3 tools/audit_coverage_fuzz.py docs/evidence/f6.2/campaigns --retain build/coverage-fuzz/evidence/RUN1 build/coverage-fuzz/evidence/RUN2 # supply all nineteen run directories
python3 tools/audit_coverage_fuzz.py docs/evidence/f6.2/campaigns
```

Retention first verifies every original artifact hash. The compact record keeps
the original manifests, complete libFuzzer logs and every final corpus input as
hex bytes in `corpus.json`, including unchanged initial fixtures. It omits the
regenerable executable, runtime archive and source tar; their original hashes
remain in the manifests. The audit checks the source tar identity by regenerating
`git archive` for the recorded commit, checks its tree and runtime lock, verifies
seed identities against that source, and requires exact completed counts,
nonzero coverage and newly selected corpus units for every target. An unresolved
crash, missing target/input or changed log refuses acceptance. The audit needs
the tested Git commit available locally; no remote check is implied.

To replay a discovered corpus input, decode its hex value into a temporary raw
file and use the matching `parser-stress --target TARGET --input FILE` command
above. Original regression fixtures retain their explicit accept/reject oracle;
newly selected coverage inputs assert the target invariants without an invented
parser-acceptance expectation.

Nineteen campaigns on clean `3fe6d37` completed 10,000 inputs each with seed
47454, nonzero coverage and newly selected corpus units. The
[retained index](../../docs/F62_CLOSE_OUT_EVIDENCE.json) distinguishes these
completed host campaigns from the complete passing `cargo xtask test`
on clean `d5f4fd2` (188 CPU access cases and the final console workflow). Every target
row above links its complete log; adjacent manifests and `corpus.json` retain
identities and exact input bytes. The compact records total about 1.5 MiB.
