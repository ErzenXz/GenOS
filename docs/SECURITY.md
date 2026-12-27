# Security assumptions, authority audit and entropy

The separate [SEC4/SEC5 trusted-update contract](TRUSTED_UPDATES.md) describes the
partial offline host verifier/A/B store and its unimplemented guest trust gates.

**Status: partial SEC1/SEC2 implementation. Experimental; no hardened profile.**
This is a source audit of the bounded single-BSP kernel, not a penetration test
or qualification for secrets. The [reference VM](REFERENCE_VM.md),
[CPU policy](CPU_STATE.md), [userspace boundary](USERSPACE.md),
[storage contract](STORAGE.md) and [network contract](NETWORKING.md) narrow it.

## Assets, attackers and trusted components

The intended assets are another process's private memory and CPU state, handles
and pending operations; console input; kernel control flow; acknowledged `/USER`
contents; and bounded service resources. `/TMP` belongs to one boot. Availability
is bounded by quotas, not guaranteed against every hostile workload.

| Principal or input | Assumption and boundary |
| --- | --- |
| Ring 3 application | May submit arbitrary syscall numbers, pointers, paths, handle bits and timing, race exit/close against pending work, and exhaust quotas. Must not acquire another process's memory or handles by guessing identifiers. Kernel code, copy routines, page tables and CPU-state entry/return enforcement are trusted. |
| Local console operator | Controls the developer console and shell supervisor. Can deliberately edit shared user files, kill owned jobs and choose offline recovery. There is no authenticated local login or separate user identity; console access is broad authority. |
| Remote network peer | Can forge, replay, reorder, truncate or flood packets and lie in DHCP/DNS/ARP/TCP. Parser bounds, exact socket/request identity and cleanup are required; plaintext peers are not authenticated. No confidentiality, TLS or general Internet-service claim exists. |
| Filesystem image provider | Can supply malformed metadata/content. Snapshot decoding must reject invalid structure. Checksums detect modeled corruption, not malicious replacement; there is no authenticated filesystem or persistent anti-rollback policy. |
| Firmware and boot image provider | Trusted UEFI, loader, kernel, initrd and toolchain establish initial execution and mappings. Checked ELF/BootInfo fields do not authenticate their producer or make arbitrary firmware pointers accessible. Secure/measured boot and signed distribution are absent. A malicious firmware can defeat the kernel. |
| CPU, microcode and hypervisor | Trusted to execute isolation, instruction feature reporting, cache/translation and random instructions as specified. One admitted BSP only. No containment of a malicious hypervisor, speculative/cache side channels, physical probing, fault injection or a compromised CPU random generator. Current mitigations and hardware qualification are incomplete. |
| Devices | Trusted emulated ATA/PIO and VirtIO devices in the named VM. Descriptor checks protect software accounting; without IOMMU containment a malicious DMA device can overwrite kernel/user RAM. Controller flush honesty is part of the storage contract. Arbitrary physical devices are outside this profile. |
| Host and VM snapshot operator | Can read/replace memory, disk and firmware. A cloned or resumed VM can repeat existing CSPRNG state and output. No rollback-resistant identity or unique nonce guarantee across snapshots exists. |

There is no user/service identity database, per-user file ownership, credential
store or externally authenticated service namespace. Process incarnations and
handle generations are object identities, not authenticated human identities.
The kernel and its in-process runtime/VFS/network services share privilege:
malicious kernel code is outside these software authority boundaries.

## Bounded authority audit

The audit follows syscall admission, deferred dispatch, completion and cleanup.
It is not an exhaustive unsafe-code or scheduler-interleaving review.

| Boundary and source | Current enforcement and remaining exposure |
| --- | --- |
| Cross-process: `capability.rs`, `endpoint.rs`, `userspace.rs`, `user_copy.rs` | The caller's typed registry and exact owner/incarnation/request identify authority; numeric PIDs/addresses alone do not authorize lifecycle control or user copying. Close/exit/fault/kill revoke handles. The call-63 ScopedReader profile denies endpoint creation/discovery and has no endpoint grants. Only coordination children may connect by PID to their exact live coordination parent. Service supervision delegates send-only endpoints tied to live service/process incarnations. EndpointService members cannot create/discover endpoints, and ambient PID connection cannot target their endpoints; general recipient/permission policy remains open. |
| Filesystem: `path_policy.rs`, `userspace.rs`, `runtime.rs` | Canonical case-insensitive paths, namespace roots, rights and live typed handles constrain operations. Writable opens and mutations require a mutable path under `/USER` or `/TMP`. Removal revokes matching handles across processes. Call 55 allows only the supplied path in the launch cwd, READ and output. This names a path, so replacement at that path remains visible. Call-63 children receive the explicitly selected READ directory as an immutable root/cwd ceiling and may open only READ objects inside it. Writable/manage opens and file-tool mutations are denied. Deferred dispatch now revalidates live rights, kind, path and cursor after exact parked identity; authority loss wakes the exact surviving request once with an error. Namespace confinement is not a multiuser permission system. |
| Services/launch: `userspace.rs`, `runtime.rs` | Console/lifecycle handles and process handles authorize supervisor actions. Call-63 children receive exactly three moved stdio ends and the explicitly resolved READ directory scope. A default-deny syscall allowlist removes ambient console/network/executable/endpoint entry and mutation calls. Initial handle and mapped-leaf budgets remain enforced during execution. Supervised service members now use EndpointService, with only lifecycle/metadata and typed endpoint send/receive/close calls. They receive one initial receive endpoint and no filesystem, output, heap-growth, stream, network or spawn authority. Call 64 receives stream operations. Built-in tasks receive mode-specific grants. The trusted console receives an explicit supervisor allowlist. |
| Network: `socket.rs`, `userspace.rs`, `runtime.rs` | Process-owned socket generations, per-owner/global listener bounds and exact transport identities constrain dispatch and completion. This change binds deferred transport authorization to the entire admitted destination, port and payload, rather than just payload length. Changed same-length bytes or destination must fail before transmission, preserving the original request. Socket close/owner cleanup retire the retained request. ScopedReader and EndpointService cannot create/discover sockets or use compatibility exchanges. Only the trusted console profile admits these calls. Its operation and byte counters do not restrict remote ports. |

The concrete corrected leak was a trusted-service confused-deputy boundary:
a modified copy of a deferred socket request could select a different peer or
same-length message while retaining a valid owner/handle/request ID. Ring 3
cannot directly overwrite that kernel request, but the runtime must not treat a
partially matched request as authorized. Host regressions use the production
socket state and test altered fields, original-request survival and cleanup.
A bounded service Ring 3 syscall campaign is implemented; broader cross-process/mixed-pressure campaigns and independent review remain open.

## SEC1/SEC2 acceptance checklist and evidence map

A checked subcriterion applies only to the stated local profile. The containing
roadmap items remain unchecked while any row is open. [Retained close-out
results](evidence/sec1-sec2/README.md) identify the tested commits, commands,
serials, manifests and hashes; test source alone is not execution evidence.

| Criterion | Status and retained local evidence or missing work |
| --- | --- |
| [x] SEC1 attacker/firmware/device/CPU assumptions | The asset/trust matrix above names the admitted single-BSP TCG reference, malicious inputs, firmware/device trust, DMA, snapshots and side-channel exclusions. Existing CPU/memory/network evidence is profile-scoped, not hostile-firmware qualification. |
| [x] SEC1 bounded cross-process/filesystem/service/network source audit | Audit table above, `userspace_authority.rs`, `sandbox.rs`; retained host suite and memory serial cover denied rights, exact deferred socket identity, six VFS authority revocations, replacement/replay denial, one error wakeup and frame/process cleanup. This is a bounded source review, not independent hostile-workload review. |
| [x] SEC1 call-63 explicit grant/attenuation | `spawn_runtime_probe.S` executes Ring 3 output/socket/endpoint/executable denials, namespace escape and READ-to-WRITE/MANAGE denial; `sandbox()` proves no file-tool admission, continuing quotas and cleanup. Existing spawn probes retain construction failure/terminal-path regressions. |
| [x] SEC1 supervised service authority | EndpointService is selected before member publication. Syscall and deferred VFS policy deny ambient filesystem/output/network/discovery/spawn; ambient PID connections cannot target service endpoints. [Retained host and two clean-source memory runs](evidence/sec1-service-authority/README.md) cover 1,960 denied calls per campaign, explicit receive, forgery/replay, queue exhaustion, revocation and exact cleanup. The full suite passed on `3fe9d02`; normal images reject the new validation proof. |
| [ ] SEC1 all native launch paths explicit; broader review | Host policy tests cover fixed launch profiles. Repeat shell compatibility and stored-program denial/cleanup probes on the guest. Mixed-pressure workloads, destination policy and further delegation classes remain open. **Blocked:** independent hostile-workload/source review requires an independent reviewer. |
| [x] SEC2 bounded entropy/reseed/failure policy | `entropy::tests` in the retained host run cover source absence, retry/health/quota exhaustion, unchanged output, old-state retirement and recovery; the reference boot records `ENTROPY_UNAVAILABLE` without weak fallback. See the exact policy below. |
| [ ] SEC2 crypto consumer migration and physical source qualification | TCP, DNS and DHCP now request entropy for public identifiers. The reference CPU still uses predictable tags. TLS and key consumers remain absent. **Blocked:** physical RDSEED/RDRAND qualification needs a named x86_64 CPU/microcode platform; ARM-hosted TCG can only emulate instruction paths. Snapshot rollback resistance is absent. |
| [ ] SEC2 local user/service/session permissions | The local supervisor checks the console incarnation and its live handles or exact service group membership for send grants. Login, provisioning, per-user file ownership and multiuser revocation remain open. |
| [x] SEC2 bounded attenuated delegation and sandbox profile | Call 63 resolves a parent READ directory, confines descendants to that scope, moves exactly three typed exclusive streams and denies mutation/ambient service discovery. `Profile::ScopedReader` is default-deny even for future syscall numbers; the default Basic profile has lifecycle and metadata calls only. Host policy/budget/stream tests plus the memory serial cover admission, denial, exhaustion, slot reuse and cleanup. General cross-user/endpoint delegation remains in the open identity row. |
| [x] SEC2 continuing handle/page resource limits | `HandleTable::set_limit` and `Heap::set_limit` only attenuate. Stream moves preflight remaining registry capacity; map rejects before backend allocation. The actual manager probe covers zero/one-page headroom, handle exhaustion then close/reuse and exact reclamation. Image/stack plus heap fit the requested leaf budget; mapper owner/table limits remain separate. |
| [ ] SEC2 wider profile/resource qualification | Per-process storage and egress admission have host tests. CPU-time accounting, durable owner quotas, destination restrictions and guest qualification remain open. |

The earlier call-63 change deliberately spans the registry, heap, stream, syscall and
VFS adapters because enforcing an admitted grant at only one entry point leaves
alternate authority paths. It changes no ABI number, wire record or disk format.
A matched older kernel/runtime image rolls back behavior; existing live grants
are not migrated. Call-63 clients needing a file handle must request capacity
beyond their three stdio ends; clients needing heap leaves must budget beyond
the initial image plus stack. READ cwd never grants mutation permission.

## Local launch policy and budgets

These changes have host checks, freestanding builds and
[guest boots](VERIFICATION.md#december-27-guest-boots) outside the reference
environment. Console and pipeline guest checks remain pending. Existing call numbers, ABI version, startup layout and disk format stay
unchanged. Revert the kernel, runtime and shell together to roll back.

* Call 55 requires a live lifecycle handle, executable and console grant at
  publication. The child can reopen the exact argument, ignoring ASCII case,
  with READ in its fixed launch cwd. It can write bounded output records.
  It cannot enumerate the directory, select another path, open sockets, discover
  services or spawn. Call 64 moves its reader and writer without path or console
  access. The init read and write fixtures name `/README.TXT` and
  `/USER/APP.TXT` respectively. Unknown calls are denied in every profile:
  service and scoped profiles return the ordinary denial, all others return
  `USER_ERROR_UNKNOWN_SYSCALL` so a program can detect a missing call.
* A stored image receives socket authority only when its envelope declares
  it. `USER_FEATURE_UDP6` (65536) selects Resolver: output, a DNS tag and
  UDP6 open, connect, send, wait, receive and close, limited to 8 connects
  and sends and 1 KiB. `USER_FEATURE_NATIVE_LISTENER` (131072) selects
  StreamListener: output and inbound TCP without connect, limited to 64
  sends and 4 KiB. Neither can open files, spawn or use another protocol.
  Declaring both, or neither, leaves ArgumentReader. The declaration is the
  build's request inside the immutable boot container, not authentication.
* Call 71 (`USER_FEATURE_SPAWN_GRANTED`, 16384) takes the first three call-63
  arguments, a regular file handle or zero, a writable flag (0 or 1) and a
  reserved zero. At least one extension is required. A readable non-snapshot
  file yields an independent READ handle in RCX with cursor zero. This grant
  can name a file outside the directory. The parent keeps its handle. Closing
  the original does not revoke the copy. Deletion and move still revoke by
  path. A fourth registry slot is needed for the copy. Failed installation
  returns the original stream ends and discards the private process.
* Writable scope requires READ and MANAGE on a mutable directory plus a parent
  profile permitting WRITE. The child can open, write, truncate, create
  directories and remove entries within the root. File tools remain denied.
  The original call 63 always selects ScopedReader.
* The service adapter grants sends only to the current slot-zero console with
  live console and lifecycle rights, or a secondary member of the exact ready
  service instance. Group teardown revokes sends. These identities last only
  within the boot and supervisor. No login or persistent credentials exist.

The runtime checks cumulative limits per process incarnation before VFS
mutation, across both volumes. A scoped writer has 256 KiB and eight creations,
the init writer 8 KiB and one creation, and the console 64 MiB and 16,384
creations. A successful short write spends the requested length. Copies spend
source length, replacements spend inserted bytes and appends reserve two extra
newline bytes. Failed operations spend nothing. Rename, truncate and deletion
do not replenish credit. Reaping retires the counters. These are admission
limits, so separate launches can still fill the shared volume.

Each console incarnation can admit 65,536 connects (UDP6 included), sends and compatibility
exchanges in total and 16 MiB of outbound application payload. Socket queue
refusals spend nothing. Compatibility attempts count even on timeout because
the peer may have received the request. Retransmissions, transport control
packets and kernel discovery traffic are outside this accounting.

The 64-case host delegation test combines bit flips, stale replacements,
duplicate closes, insufficient child capacity, stream rollback and cleanup.
The memory harness requires `SECURITY_GRANTED_SPAWN_READY` after the Ring 3
entry and manager probes. The normal image rejects this marker.

## CPU-seeded cryptographic entropy

`kernel/src/entropy.rs` provides a kernel-only, allocation-free `fill` service.
Boot makes one 32-byte probe and logs either `ENTROPY_READY` or
`ENTROPY_UNAVAILABLE`; it never logs random bytes. Missing entropy permits the
offline console to boot but must cause future secret-requiring operations to
fail. There is no userspace random syscall or current TLS/key consumer. TCP initial
sequences (active, passive and compatibility), DHCP transactions and shell DNS
queries use a fresh word when available. Call 72 (`USER_FEATURE_DNS_ID`,
32768) takes six zeros and returns a public 16-bit DNS tag or an error. Only
`Unsupported` selects the legacy unauthenticated protocol identifiers, including
a wrapping per-process DNS counter. Busy, health or retry failure rejects the
operation. Never use these public tags as secrets or authentication.

Policy:

1. CPUID gates all random instructions. Prefer RDSEED if advertised; otherwise
   use RDRAND if advertised. With neither, return `Unsupported` before executing
   an instruction. An advertised but failing source never downgrades to the other
   instruction, a clock, an address, a PID or a fixed seed.
2. Obtain five successful 64-bit samples, discarding the first and collecting
   four into a 256-bit seed. Retry each sample at most ten times, checking the
   intrinsic's carry result. Fifty instruction attempts is the maximum per
   seed. Exhaustion returns an error; RDSEED provides no fairness guarantee, so
   this bound can reject a healthy but temporarily unavailable source.
3. Reject zero, all-one and consecutive equal successful words, including across
   reseeds. Health failure latches for the boot; no later request retries or
   uses buffered old output. These are stuck-source sanity checks, not an entropy
   estimate, SP 800-90B certification or detection of a malicious CPU/hypervisor.
   RDSEED/RDRAND randomness and correct CPU microcode remain explicit trust
   assumptions. RDRAND-only seeding relies on the CPU's internal CSPRNG.
4. Instantiate the maintained RustCrypto `chacha20 = 0.10.2` `ChaCha20Rng` with
   `rng` and `zeroize` features only. Default cipher features are off. Exact
   package identities/checksums are in `Cargo.lock`; `zeroize = 1.9.1` clears the
   seed scratch buffer and continuous-test word on drop. The crate clears its
   key and buffered output on drop. Transient compiler/register copies and full
   memory-disclosure resistance are not established by these erasures.
5. Accept at most 256 bytes per call. Charge output rounded up to four bytes
   because the RNG discards subword suffixes. Reseed before the next call would
   exceed 1 MiB charged output. Drop expired RNG state **before** obtaining the
   next seed. Any seed/reseed failure leaves the caller's output unchanged and
   retains no usable old generator; transient exhaustion permits another bounded
   attempt on the next call. No wall-clock reseed is promised. Boot always seeds
   fresh; no seed is stored on disk. There is no early-boot weak output mode.
6. A nonblocking `ScopedCell` owns global state. Reentry/contention returns `Busy`;
   callers must propagate or handle it without spinning in IRQ context. The
   existing single-BSP/coordinator policy still applies. There is no public
   seed/reset/clone API for the global generator.

The target Cargo configuration forces `chacha20_backend="soft"`; kernel code
must not use SSE/AVX or runtime vector detection while user CPU state is live.
The crate's optional architecture dependencies remain locked, but the selected
kernel backend uses integer operations. The upstream crate reports a prior
NCC Group audit; that report does not establish an independent audit of this
exact release, RNG wrapper, seeding policy or GenOS integration.

Tests cover absent instructions, RDRAND-only operation, bounded retry failure
and recovery, stuck/extreme/repeated words, failure latching, quota exhaustion,
reseed failure dropping old state, cross-reseed health checks, successful reseed,
request-size denial and unchanged output on failure. Deterministic injected
sources test policy rather than proving physical entropy quality. The normal
reference CPU lacks these random features and reported unavailable;
physical CPU entropy qualification and VM snapshot handling remain open.

## Review, migration and remaining gates

The entropy service adds no userspace ABI or storage format. Rollback restores the previous
kernel bundle; no seed migration exists. Future crypto consumers must use this
fallible service, establish their own authentication/time/trust prerequisites,
and reject unavailable entropy. Before a hardened profile, complete the unchecked acceptance rows above,
independent crypto/integration review and the
remaining [Stage 6](../ROADMAP.md#stage-6--security-identity-and-trusted-distribution)
gates. CPU random instructions alone do not establish those properties.

### Historical entropy slice (2026-10-19)

Historical development checks on 2026-10-19 (the following generated build paths
are historical pointers, not the retained close-out capsule above): `cargo test -p kernel --lib` passed
378 tests, including eight entropy and sixteen socket tests; kernel library and
binary strict Clippy passed for `x86_64-unknown-none`. These deterministic tests
and target builds are not hardware random-source qualification.

`cargo xtask test` then passed on clean implementation commit
`53fb65197951b9de4f839500aadcecea7ea00138`. Its ten validation and three
normal/recovery manifests all report passed, including network faults, standalone
SDK execution, allocation rollback, six protection probes, normal debug/release
and recovery. Local log: `build/sec-full-test.log`, SHA-256
`281f7fe6b00b7919b67c284d0893fa20e803934d84a782eeb180ef8e56c63c39`.
Manifests are under `build/validation-evidence` and `build/normal-evidence`.

Three additional TCG CPU variants of the saved validation image passed
`ENTROPY_READY` and `GENOS_READY`: both instructions on, RDRAND-only and
RDSEED-only. They change only the reference CPU's `rdrand`/`rdseed` flags;
the normal reference retains its unavailable behavior. The saved image SHA-256
is `0a2307e28b726ec29165bdb33a6a9ff944f29df946094cde865bca2dc490977e`;
commands, image/serial hashes, logs and the bounded local probe script are retained
in `build/sec-entropy-variant`. These are emulated instruction-path tests, not
physical entropy-quality evidence or additional admitted reference profiles.

The generated unsafe inventory was already stale at starting commit `29ca305`;
the separate evidence commit refreshes that inherited source context along with
the one new entropy instruction block. It makes no semantic safety certification.
The resulting inventory check and all eleven inventory regression tests passed.

Primary references: [Intel DRNG implementation guide](https://www.intel.com/content/www/us/en/developer/articles/guide/intel-digital-random-number-generator-drng-software-implementation-guide.html),
[RustCrypto crate security/configuration](https://docs.rs/chacha20/0.10.2/chacha20/),
[ChaCha20Rng contract](https://docs.rs/chacha20/0.10.2/chacha20/struct.ChaCha20Rng.html).


## October 21 committed-source close-out attempt

The [retained capsule](evidence/sec1-sec2/README.md) records a complete passing
`cargo xtask test` on clean `4d44348`, plus all three fresh emulated entropy CPU
variants. The implementation is `0a22fda`; subsequent commits retain evidence and
update the source-bound guarantee map without changing runtime/test behavior.
The memory run requires unique ordered sandbox/quota and six-operation VFS
revocation/wakeup/replay proofs, alongside existing native-spawn terminal and
rollback proofs. Normal images reject those validation-only markers. The
[verification script](evidence/sec1-sec2/verify.py) checks retained hashes and
source/result identities without generated images. Every checked subcriterion
above has evidence in this capsule; unchecked software work and named external
dependencies prevent closing either whole item.

## October 26 supervised-service authority slice

[Retained evidence](evidence/sec1-service-authority/README.md) binds the
EndpointService change to implementation `5cdd09f` and the complete passing
`cargo xtask test` on clean `3fe9d02`. Supervised service launch no longer selects
Developer. Each service receives its precreated typed receive endpoint, with
additional sends available only through trusted explicit delegation. Profile
admission denies filesystem, ambient output, endpoint creation/PID discovery,
network, heap-growth, stream and spawn calls; deferred VFS dispatch rechecks that
policy. Developer PID connection cannot target a service endpoint.

The finite Ring 3 campaign repeats all 245 denied call numbers in 0..256 eight
times. WRITE, compatibility read, PID connect and UDP socket open have valid
arguments; most other denied calls have zero arguments. Host policy tests cover
the exact allowlist and unknown numbers. This establishes bounded admission
behavior, not well-formed syscall fuzzing or general hostile-workload
qualification. Explicit receive, forged/wrong-role/stale handles, a full queue,
one VFS error wakeup, replay denial and exact reclamation accompany the denials.

Remaining at that revision: migrate call-55 and other developer/native launch
paths' filesystem/network/discovery/output authority while retaining shell
compatibility, implement general attenuated delegation and egress policy, and
retain broader hostile cross-process/mixed-pressure campaigns. These are not
Linux/KVM blockers. Independent review still needs an independent reviewer and
stays **Blocked**. SEC1 remains Partial; no hardened or production claim follows.
