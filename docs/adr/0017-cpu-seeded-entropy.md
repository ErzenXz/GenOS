# ADR-0017: Bound CPU-seeded entropy and fail without weak fallback

- **Status:** Proposed; implements a bounded SEC2 slice, independent review open.
- **Date:** 2026-10-19
- **Decision owners:** kernel/security maintainers
- **Related roadmap:** SEC1/SEC2
- **Supersedes:** None

## Decision and context

The kernel previously had no cryptographic entropy service. Introduce a fallible,
kernel-only ChaCha20 RNG seeded from CPUID-gated RDSEED or, when absent, RDRAND.
The complete [security contract](../SECURITY.md) states trusted CPU/firmware/device
assumptions, exact seed/reseed/health/retry budgets and remaining authority gaps.
Use maintained RustCrypto `chacha20` rather than a local primitive. Force its
integer backend to preserve the kernel's soft-float CPU-state policy.

The single global owner uses nonblocking exclusive access. Requests over 256
bytes fail before mutation; expired state is dropped before reseeding at the
1 MiB charged-output boundary. Missing hardware or failed seed generation never
falls back to predictable values. Health failures latch; transient instruction
exhaustion permits a later bounded retry. Errors leave output unchanged. There
is no allocation, asynchronous cancellation, persistent seed, user reset or
userspace ABI. Boot reports availability and may continue the offline console.

## Alternatives and consequences

Timing/address-based seeds cannot establish secret unpredictability. Direct
random-instruction output on every request increases dependence on hardware
availability and gives no software expansion. Handwritten ChaCha or hash mixing
would add an unreviewed primitive. An external entropy device or firmware source
could diversify CPU trust, but has no current admitted ownership/provenance
contract. It remains future work rather than an automatic fallback.

The selected policy trusts the CPU/hypervisor and microcode. Stuck-word checks
cannot detect an adversarial generator. Software state is not immediately
rekeyed after each call; memory compromise can expose prior/future output within
a seed epoch. Snapshot clones can repeat state. No forward-secrecy, cloned-VM
uniqueness, entropy certification or sensitive-data readiness claim follows.
Dependency checksums, zeroization features and upstream prior audit history
are recorded, without claiming that this exact integration is independently
audited. Full provenance/update policy remains SEC6.

## Verification and rollback

Deterministic source tests cover missing features, exhausted retries, health
failure, unchanged output, successful generation/reseed, request/output quota
exhaustion and retirement of expired state. Build the actual soft-float kernel
and run existing clean-commit system tests. The reference CPU's unavailable
path is retained in serial output; a physical random-source campaign remains
open. Reverting this kernel slice requires no ABI/storage migration. Consumers
added later must not silently substitute predictable output when reverting.
