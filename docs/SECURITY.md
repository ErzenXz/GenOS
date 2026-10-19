# Security assumptions, authority audit and entropy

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
| Cross-process: `capability.rs`, `endpoint.rs`, `userspace.rs`, `user_copy.rs` | The caller's typed registry and exact owner/incarnation/request identify authority; numeric PIDs/addresses alone do not authorize lifecycle control or user copying. Close/exit/fault/kill revoke handles. Endpoint discovery by live PID is intentionally ambient: any process can connect to a published endpoint. Service-specific authorization/attenuated endpoint delegation remain open. |
| Filesystem: `path_policy.rs`, `userspace.rs`, `runtime.rs` | Canonical case-insensitive paths, namespace roots, rights and live typed handles constrain operations. Writable opens/mutations remain restricted to `/USER`; removal revokes matching handles across processes. Every process currently starts with a root namespace (children inherit parent scope); all may request shared file opens. Namespace confinement is not a multiuser permission system. Deferred VFS admission checks exact parked payload/identity; the audit leaves pre-dispatch live-handle revalidation after independent revocation as additional work. |
| Services/launch: `userspace.rs`, `runtime.rs` | Console/lifecycle handles and process handles authorize supervisor actions. Normal children receive neither console nor lifecycle handles, but filesystem opens, socket creation and endpoint discovery are still ambient. Native spawn therefore does **not** yet satisfy SEC1's explicit capability-only grant criterion. General spawn/delegation profiles must remove those ambient entry points or explicitly grant them. |
| Network: `socket.rs`, `userspace.rs`, `runtime.rs` | Process-owned socket generations, per-owner/global listener bounds and exact transport identities constrain dispatch and completion. This change binds deferred transport authorization to the entire admitted destination, port and payload, rather than just payload length. Changed same-length bytes or destination must fail before transmission, preserving the original request. Socket close/owner cleanup retire the retained request. No per-service egress/port policy exists. |

The concrete corrected leak was a trusted-service confused-deputy boundary:
a modified copy of a deferred socket request could select a different peer or
same-length message while retaining a valid owner/handle/request ID. Ring 3
cannot directly overwrite that kernel request, but the runtime must not treat a
partially matched request as authorized. Host regressions use the production
socket state and test altered fields, original-request survival and cleanup.
Broader hostile Ring 3 syscall campaigns and independent review remain open.

## CPU-seeded cryptographic entropy

`kernel/src/entropy.rs` provides a kernel-only, allocation-free `fill` service.
Boot makes one 32-byte probe and logs either `ENTROPY_READY` or
`ENTROPY_UNAVAILABLE`; it never logs random bytes. Missing entropy permits the
offline console to boot but must cause future secret-requiring operations to
fail. There is no userspace random syscall or current TLS/key consumer. Existing
predictable TCP initial sequences and transaction identifiers have not been
migrated to this service; their protocol security remains open.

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

This adds no userspace ABI or storage format. Rollback restores the previous
kernel bundle; no seed migration exists. Future crypto consumers must use this
fallible service, establish their own authentication/time/trust prerequisites,
and reject unavailable entropy. Before a hardened profile, complete explicit
spawn/delegation, user/service/session permissions, sandbox/egress policies,
resource-limit qualification, independent crypto/integration review and the
remaining [Stage 6](../ROADMAP.md#stage-6--security-identity-and-trusted-distribution)
gates. CPU random instructions alone do not establish those properties.

Local development checks on 2026-10-19: `cargo test -p kernel --lib` passed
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
