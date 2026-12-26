# Trusted updates: offline store and UEFI selection (SEC4/SEC5)

**Status: Partial.** `cargo xtask update` implements an offline, operator-owned
host store and an optional UEFI A/B handoff. Guest run pending. It does not update a running guest,
authenticate the current boot chain, or qualify automatic distribution.
The [decision](adr/0027-offline-trusted-update-store.md) and
[retained results](evidence/sec4-sec5/README.md) delimit the evidence.

## Trust boundaries and provisioning

An authenticated local operator supplies a known-good initial image, its release
number, the supported ABI, and a TUF root whose SHA-256 pin was obtained through
an independent trusted channel. `provision` checks that exact pin and the root's
self-signature threshold. A self-signature is not proof of provenance. There is
no shipped production root or key ceremony yet; never provision from a root and
pin received together from an untrusted mirror. Test fixtures contain synthetic
private seeds, which are not release keys.

The store directory and all its ancestors, the host clock, toolchain and local
operator are trusted. The directory must be private to that operator and on one
filesystem supporting same-directory atomic rename, file synchronization and
directory synchronization. An exclusive host file lock prevents cooperating
updaters from racing. A writer to the store can replace state or images; a host
administrator/snapshot operator can roll back the whole store. This slice has
no TPM/monotonic hardware counter, remote witness, secure boot or disk-attacker
resistance. Image hashing does not address those threats.

Input repository files may be malformed, replayed, expired, truncated or signed
with revoked/untrusted keys. Only local flat files are fetched. There is no HTTP
transport, TLS configuration, credential handling or plaintext network fallback.
The directory structure/ancestors themselves are operator controlled; concurrent
host filesystem replacement/symlink races are outside this profile.

## Maintained verifier evaluation

Evaluated 2026-10-26: `tough = 0.24.0` is selected for the host client, with
default features disabled and `ExpirationEnforcement::Safe` explicit.
[`tough`'s API](https://docs.rs/tough/0.24.0/tough/struct.RepositoryLoader.html)
accepts an out-of-band root, sequential root updates, role signature thresholds,
expiry, target hashes/lengths and rollback metadata. Its crypto uses AWS-LC;
GenOS adds no signature, canonicalization or hash primitive implementation.
RustCrypto `sha2 = 0.11.1` hashes local image/state descriptors. Dependency
identities and checksums are locked. The UEFI loader also uses sha2. TUF
verification stays on the host. No independent audit of this exact integration
is claimed.

The alternative [`tuf`](https://docs.rs/crate/tuf/0.3.0-beta14) has an explicitly
unstable beta API; its stable `latest` documentation resolves to an older 0.2
line. `tough` provides the required filesystem transport and root/target access
without requiring a new guest async/crypto platform. This is an API/maintenance
evaluation, not a comparative security certification.

Two upstream details require application policy:

- [`read_target`](https://docs.rs/tough/0.24.0/tough/struct.Repository.html)
  returns bytes before checksum validation finishes. The tool consumes the
  complete stream successfully before publishing a verified download.
- The [datastore implementation](https://docs.rs/crate/tough/0.24.0/source/src/datastore.rs)
  writes metadata without a durable atomic transaction. Each refresh therefore
  uses a disposable cache seeded from selected state after durable root preflight.
  The wrapper publishes whole state records at the role boundaries below.
  Startup uses that selected root, never silently the provisioning root.

The workflow follows `tough`'s supported TUF client behavior. It does not claim
complete conformance to the latest TUF specification or all optional TAPs.

## Versions, time, rotation and recovery

TUF role versions and expiry are enforced by the verifier. Before loading the
non-root roles, the wrapper reads sequential roots, checks exact version
succession and both old/new signature thresholds through `tough`'s schema
verifier, and durably publishes each root with its clock sample. Timestamp and
snapshot checkpoints are cleared in that same transaction whenever either key
set changes. The wrapper does not read the next root until publication completes.
This also preserves intermediate rotations when a chain returns to an earlier
key set. The image release/hash floor never resets. A failed root publication
poisons the session; reopening selects only the complete old or new checkpoint.

The subsequent `RepositoryLoader` transport refuses all root requests, so it
cannot introduce a second, uncheckpointed chain. Intermediate root expiry is
intentionally deferred, matching pinned `tough 0.24.0`'s `load_root`; the safe
loader checks final root expiry before non-root acceptance. Missing successor
files end the chain. Other file errors, non-regular files, oversized metadata,
malformed signatures and nonsequential versions fail closed. The version guard
still reserves 16 versions before refresh, and the existing 16-advance work
bound retains completed root progress on exhaustion. Each root publication
reserves seven sequence increments, leaving six for the remaining lifecycle.
These integration assumptions require review before upgrading the verifier.

A failed timestamp/snapshot/target refresh still checkpoints trusted non-root
role/time advances already written by `tough`. Datastore I/O/serialization
failures retain the previous selected non-root checkpoint. The wrapper rejects
missing/truncated root/time records, malformed cached roles and unexpected
loss of selected role records before publication.

The pinned loader awaits its cache writes before requesting the next role.
The transport suspends each non-root metadata request until the store owner
publishes the clock before timestamp, timestamp before snapshot and snapshot
before targets. The final checkpoint selects targets before image retrieval.
These intermediate writes share the current sequence while the store is locked
and candidate-free. The final refresh publication consumes one increment as
before. No boot token can be issued in between. A stop during verification or
before rename may lose the current unacknowledged step. Reopen never imports a
scratch cache. Recheck the request order and cache semantics on verifier upgrades.

The trusted host wall clock is required. `tough` also checkpoints its latest
observed time and rejects a clock that moves backwards. Missing reliable time
does not enable an unsafe expiry mode. Correct time or obtain a valid sequential
root/metadata refresh through the authorized operator; do not delete trust state
to bypass expiry. Authenticated time bootstrap for a guest remains open.

The signed `genos.img` target must have nonzero length at most 16 MiB, a positive
release newer than the confirmed image, the provisioned numeric `abi`, and
`profile: "genos-x86_64-qemu-v1"` in its custom metadata. A verified candidate
raises a persistent `(release, sha256)` floor. Recovery may select the previously
confirmed image below that floor, but cannot admit a different image at the same
floor release or any lower new release. Repeating the same candidate permits
authorized retry after interruption. For the current user ABI the boot envelope checks below also apply.
Full runtime compatibility requires guest evidence.

Missing, unparseable, unsupported or structurally invalid state fails closed,
including malformed nested role/time checkpoints and invalid image bounds/hashes.
Cached non-root roles without their clock checkpoint are rejected; the initial
provisioning root alone may have no clock sample yet.
An Attempted candidate must carry the exact nonzero selected sequence token;
earlier phases must carry token zero. A confirmed image at the release floor
must have that floor's hash.
This does not detect every valid-JSON alteration by a writer to the trusted store.
Provisioning refuses an
existing directory; reopening never reconstructs trust from whichever slot looks
newest. Preserve the directory for operator inspection and recover a separately
authenticated checkpoint/installation. If provisioning stopped before *any*
state was published, an operator may remove that incomplete store and repeat the
original out-of-band provisioning. There is no automatic destructive repair.

## Lifecycle and durable layout

`state.json` format 1 owns the root, role/time checkpoints, ABI, monotonically
checked sequence, release/hash floor, confirmed slot and optional candidate.
`slot0.img` and `slot1.img` hold complete images. `download.img` is a verified
staging artifact; it is not a boot choice. `.prepare-*` files are private,
unselected writes. `.prepare-cache-*` directories hold disposable verifier
metadata inside the same exclusive store ownership boundary. State corruption
has no alternate-slot guessing fallback; scratch caches never restore trust.

1. **Download:** the filesystem transport reads bounded untrusted bytes. It
   accepts only top-level TUF role names/versioned roots and flat target paths.
   No downloaded prefix has installation authority.
2. **Verify:** TUF authenticates metadata and the entire target stream; custom
   ABI/profile/release policy then admits the candidate. The download is synced
   before the Verified state is atomically published. Trust metadata commits
   first, independently of image acceptance.
3. **Install:** rehash the verified download and publish it only into the
   inactive slot. Sync the image before publishing Installed. The confirmed
   slot is never overwritten by an unconfirmed candidate.
4. **Activate:** rehash that slot and publish Pending, without changing the
   confirmed image. Activation alone is not boot or success.
5. **Boot selection:** the host model rehashes the candidate and durably records
   Attempted with a unique nonzero sequence before returning its path/token.
   The next selection without confirmation abandons the candidate and selects
   the confirmed image. A stop before actual invocation may consume the attempt;
   recovery favors the confirmed image over repeated unconfirmed boot loops.
6. **Health:** the authorized host operator supplies that exact attempt token to
   `confirm`, which rehashes the image and atomically makes it confirmed. Wrong,
   stale, duplicate, pre-boot and previous-attempt tokens fail. This is an API
   contract for a future loader/health channel, not actual guest health evidence.

`recover` is an explicit operation for the same authorized host operator. It
selects only the last confirmed, revalidated image, clears the candidate and
removes staging bytes while retaining trust/time/release floors. On open, the
exclusive owner removes only reserved `.prepare-*` files and
`.prepare-cache-*` directories, and discards an unselected download if there is
no candidate. It validates the complete scratch inventory before deleting any
entry. Cache directories may contain only the five known role/time filenames,
each a regular file at most 64 KiB; empty, truncated and partially removed caches
are disposable, never recovery authority. Unknown names, symlinks, nested
directories, oversized files or excess entries fail closed without removing
other scratch entries. Cleanup unlinks validated files explicitly, removes empty
cache directories and syncs the store directory. A stop during cleanup leaves a
subset that the next opener can reclaim, including at sequence exhaustion.
Store enumeration is capped at 32 entries (including cache directories), with at
most five files per cache. Excess requires operator inspection rather than
unbounded cleanup. An interrupted client no longer leaves its verifier cache in
the general OS temporary directory. Store format 1 is unchanged; older tools
reject interrupted cache directories, so reconcile with the current client
before downgrading the tool.
Dropping the owner explicitly unlocks before closing its file, so transient
descriptors inherited by unrelated concurrent host forks cannot retain ownership.

Every publication writes a same-directory temporary file in two parts, syncs the
file, renames it, then syncs the directory. A failed publication poisons that
open session; the caller must reopen and reconcile old/new state. No uncertain
operation returns a durability acknowledgement. Staging cleanup has injected
boundaries before removal and after removal/directory sync. Cleanup failure
also poisons the session, including after a completed final confirmation at
sequence exhaustion; reopening reconciles selected state and repeats cleanup.
Forward phases reserve all
remaining state publications (6 at stage plus one for every root advance,
4 at install, 3 at activation and 2 at attempted boot), including health confirmation or failed-health recovery.
An insufficient budget rejects the phase before mutation. Sequence exhaustion
rejects further mutation but still permits hash-revalidated confirmed-image
selection with token zero. Even a legacy exhausted store with an unconfirmed
candidate selects only its confirmed image; it requires offline operator recovery
before further updates, without resetting its trust/release floors. A poisoned
session must still reopen before any selection. Root versions too near `u64::MAX` are refused before invoking
upstream version arithmetic. Each metadata file is capped at 64 KiB by the
transport itself (even when a signed length would override upstream limits),
the aggregate selected JSON at 2 MiB, and a refresh at 16 root advances. Target
memory and disk work are bounded by the 16 MiB image cap; no size claim is made
for build-tool dependencies or allocator overhead.

## Operator commands

Use a new private host scratch directory outside the repository; substitute an
independently obtained root pin and a separately authenticated initial image.

```sh
cargo xtask update provision STORE ROOT.json ROOT_SHA256 INITIAL.img ABI RELEASE
cargo xtask update stage STORE METADATA_DIRECTORY TARGET_DIRECTORY
cargo xtask update install STORE
cargo xtask update activate STORE
cargo xtask update boot STORE
# Only after authorized health evaluation of the returned attempt:
cargo xtask update confirm STORE ATTEMPT
cargo xtask update status STORE
cargo xtask update recover STORE
```

`boot` prints a **host model selection**; it neither invokes QEMU nor changes
firmware. Host filesystem access is the authority boundary; the commands do not
invent a local user login or a guest recovery credential.

## Acceptance evidence and remaining work

The retained command results identify exact source commits. Host tests exercise
real signed Ed25519 TUF fixtures, root rotation and both signature thresholds,
all four role expiry failures, failed-refresh version retention, clock rollback,
malformed/signature/hash/length failures, profile/ABI denial, image/root/sequence/
directory exhaustion, exclusive ownership, staging cleanup, two-slot reuse and
stale health tokens. The publication matrix runs 7 operations × 37 fault-position
combinations: 87 actual injected interruptions and 172 successful controls whose
positions lie beyond that operation's boundaries. The test asserts both outcome
counts. Six additional interruptions cover final confirmation/recovery cleanup
at exact sequence exhaustion, requiring reopen and idempotent cleanup. Invalid
phase tokens, missing/truncated cache records and snapshot-only key rotation
with early/later refresh failures have dedicated regressions. Every case in the
publication matrix reopens a real
filesystem store and requires an intact confirmed image and usable recovery.
Provisioning has a separate 18-case matrix: 17 injected interruptions surround
directory creation, exclusive ownership, initial image/state publication and
parent-directory sync; one control completes all boundaries. Thirteen cases
have no selected state and refuse reopening. Only an explicit operator removal
of that incomplete fixture permits reprovisioning with the original authenticated
inputs. Five cases reopen the complete selected initial image and trust root.
Existing directories are never automatically replaced. Tests also exercise real
2-of-3 quorums for provisioning, each non-root role and both sides of root
rotation, rejecting insufficient, repeated and unauthorized signers.
Faults split file writes and surround
sync/rename boundaries; the old or new selected transaction is permitted.
The additional real-process matrix sends SIGKILL at all 17 provisioning
boundaries, 12 boundaries across two sequential root publications, and all 87
lifecycle publication/cleanup boundaries, plus 17 reopening/scratch-cleanup
boundaries. The blocked child has no opportunity
to unwind owners or run tempfile destructors. Parents wait for exit, reopen the
store, check complete selected trust/images and preserved release floors, and
exercise authorized recovery or explicit incomplete-store reprovisioning.
Root cases check atomic key resets and revoked-signer denial after reopening;
sequence-capacity, clock-rollback and malformed successor cases retain selected
state unchanged. Twelve partial-cache cases cover all six file-count subsets at
ordinary and exhausted sequence values. Negative cache inventories retain every
scratch entry and selected-state byte; file/directory symlinks are never followed.
Every killed staging child leaves a cache inside its store, and reopening removes
it. The reopening SIGKILL matrix preserves exact selected trust/state bytes and
revalidates the confirmed image after each cleanup interruption. These are host process stops at I/O boundaries, not device
power-cut qualification or stops inside non-root upstream verification.

Remaining SEC4: shipped trust roots and production offline-key ceremony,
threshold/key custody review, independent verification of role checkpoint ordering,
independent review/conformance, guest trusted time, and rollback-resistant state
against disk replacement/VM snapshot. Remaining SEC5: UEFI A/B execution,
firmware persistence qualification,
authenticated boot-attempt/health communication, actual guest boot/failure and
recovery tests at every phase and device power-cut qualification. Boot images are separate from `/USER`.

## Criterion/evidence map

| Criterion | Current local evidence | Still required |
| --- | --- | --- |
| SEC4 provisioning and root authority | Synthetic pinned roots; distinct 2-of-3 quorum tests; 17 provisioning SIGKILL cases in `update_crash_tests.rs` | Shipped roots, key custody ceremony and independent review |
| SEC4 rotation/revocation durability | Two-root SIGKILL matrix; exact version, dual thresholds, atomic resets and revoked-key denial; root work/sequence/clock exhaustion tests | Independently reviewed conformance and upstream datastore review |
| SEC4 expiry/compatibility/anti-rollback | All-role expiry, ABI/profile/hash/length denial and persistent role/time/release floors in host tests | Guest trusted time, guest compatibility execution, protected rollback anchor against disk/VM snapshot replacement |
| SEC5 separated phases and recovery | Seven-operation publication matrix plus 87 lifecycle and 17 scratch-cleanup SIGKILL boundaries; reopen, exact health-token denial, confirmed-image preservation and cleanup | UEFI A/B guest evidence, device persistence and authenticated attempt/health channel |
| SEC5 interruption qualification | Host file-sync/rename, process-stop and sequence-exhaustion tests; retained exact-source full runs linked above | Actual guest boot/failure/recovery at every phase and physical power-cut qualification |

The retained complete full-regression pass covers root-durability commit
`f3c3099`. Cache follow-up `2ee6382` passes all 148 xtask and 759 kernel host
tests, but two locked full attempts stop at the unchanged 30-second TCG
serial-input readiness deadline before challenge issuance. Its full regression
remains incomplete; the [evidence report](evidence/sec4-sec5/README.md) retains
both failures and the precise source distinction.

There is no Linux/KVM dependency for the remaining software work. The
x86_64 TCG profile requires QEMU, mtools and OVMF on the host. Physical interruption and
protected hardware-anchor qualification require a named physical x86_64 platform.
Independent review requires a separate reviewer. No such evidence is claimed.

## Test root and custody rehearsal

Use disposable offline media and synthetic test keys only. The fixture seeds
are public. Anyone can sign as those identities. Never enroll these roots in
a distributed build or use the rehearsal to handle real secrets.

1. Assign three test custodians per role, each holding one distinct test signer
   on separate offline media. Record role, public key ID, custodian, version,
   expiry and threshold (two of three) in a second operator's inventory.
   Keep role sets disjoint. Give the repository publisher only signed files.
2. Have two root custodians independently compare the canonical signed root
   with that inventory before signing. Assemble the signatures, freeze the
   exact JSON bytes and compare their SHA-256 on two offline readers. Deliver
   the digest and expected version separately from the file. Check both with
   the enrolling operator, including expiry against trusted time. The tool
   checks the pin and self-threshold. Refresh enforces final root expiry.
3. Independently verify the baseline image digest, release, profile and ABI.
   Set `umask 077`, provision a new store under a private directory with the
   commands above and compare status with the enrollment record. Retain an
   offline copy of the selected checkpoint and images after each promotion.
   Record their digests and latest floors separately to detect stale restores.
4. For loss or suspected disclosure, stop publication. Remove the affected
   signer, enroll a replacement and issue the next sequential root signed by
   both old and new quorums. Refresh affected metadata, test rejection of the
   removed key, then retire all affected media and backup copies. If the old
   quorum is unavailable or compromised, quarantine the store and repeat
   independent enrollment with reviewed floors. Never lower them to resume.
5. Run `cargo test --locked --offline -p xtask update::threshold_tests` for
   synthetic signer and rotation checks. These tests simulate distinct keys
   in one process. They cannot verify separation of human custodians.

## Boot envelope decision and migration

Use `cargo xtask update pack OUTPUT KERNEL.ELF INITRD.GRD RELEASE` before
signing the complete output as genos.img. The command refuses replacement and
prints the current user ABI and SHA-256. The trusted initial image uses the
same layout. Provision, stage (after TUF authentication, before raising the
floor) and stored image reads enforce this envelope for the loader's current
user ABI. Other ABI numbers retain the opaque host laboratory behavior and
cannot be exported for this loader. Existing opaque stores at the current ABI
require the old tool for offline inspection. Preserve their checkpoints and
floors during separate authenticated enrollment. Do not relabel old bytes.

GENOSAB1 is a kernel and initrd bundle for the fixed x86-64 loader, separate
from the FAT disk containing the loader. The first 512-byte block holds the
eight ASCII magic bytes, little-endian u64 ABI and positive release, then u32
kernel and initrd lengths. All remaining header bytes are zero. Both payloads
follow consecutively with minimal zero padding to 512 bytes, 16 MiB total
maximum. Admission checks the loader ELF plan and exact GRD1 framing, up to
1,024 records and unique INIT.ELF and SHELL.ELF with ELF magic. Userspace
executable validation still belongs to the kernel. No new BootInfo fields.
The loader reuses the locked RustCrypto SHA-256 with UEFI software codegen.

## Single-use ESP selection

The UEFI loader opens `\EFI\GENOS\SELECT.BIN` on its own filesystem.
Only NOT_FOUND selects the original kernel/initrd search. A present plan must
be exactly three 512-byte blocks. Block zero is immutable. GENOSPL1 and a
little-endian u64 attempt (neither zero nor maximum) precede two descriptors
for STABLE.IMG and TRIAL.IMG. Each has a positive u64 release, u64 byte
length and SHA-256. Trial must be newer. Bytes 112..480 are zero and the
last 32 bytes hash the preceding 480. A damaged header stops boot. Files are
bounded before allocation, then checked against the plan and envelope.

Blocks one and two start zero. An event fills a block with its tag and
replaces bytes 1..33 with the plan checksum. Before returning trial bytes
the loader writes attempt (1) to block one, flushes and reads it back.
Failure stops handoff. A later boot requires exact attempt and health (2 in
block two) to select the promoted trial. Otherwise any consumed attempt or
invalid trial causes recovery (3 in block two) before returning stable bytes.
An incomplete nonempty outcome permits only the checked stable image. A
missing or damaged selected stable image stops boot. Recovery closes health
authority. Events are never reset in place. A stop before attempting can
leave a pending plan, and a stop after flush can consume an unused attempt.

This layout assumes exclusive trusted ESP ownership and firmware flush
semantics. The digests detect damage. An ESP writer can forge state, erase
the attempt or delete the selector to force legacy boot. No secure boot,
hostile storage defense or atomic FAT update is claimed. Keep the previous
authenticated medium offline until the replacement is qualified.

## Offline ESP handoff and interruption procedure

1. After activate, run `cargo xtask update export STORE NEW_DIR` in place
   of host-model boot. Use a private, nonexisting output outside the store.
   Export syncs and checks both images, consumes the host attempt, then writes
   SELECT.BIN and publishes the directory. The printed token identifies this
   export. It proves neither guest execution nor health.
2. With the VM stopped, put the three files in EFI/GENOS on a **fresh**
   writable test ESP with the matching loader. Copy SELECT.BIN last and
   verify all bytes before use. Never start from the export twice, use a
   snapshot drive or restore its pending selector. Keep exactly one active
   ESP. For successive updates build a new medium from the confirmed store.
3. After an independently observed successful trial, stop the VM. On the
   mounted ESP run `cargo xtask update esp-confirm STORE EFI/GENOS TOKEN`.
   It checks the locked store attempt, plan, consumed event and trial bytes
   and syncs the decision with readback. After verifying the promoted boot,
   run `cargo xtask update confirm STORE TOKEN`. Before promotion the same
   operator can run `cargo xtask update esp-recover STORE EFI/GENOS` to
   close an undecided plan against the checked stable image. After recovery
   or automatic fallback verify stable boot, then run
   `cargo xtask update recover STORE`. Do not use host commands to advance
   a different lifecycle while the ESP is active.
4. The ESP and host store are separate durability domains. After an error
   stop, reopen and inspect both. Never boot a partial export or a leftover
   `.genos-esp-*` directory. Discard only identified private scratch. If
   an attempt was consumed without a complete export, retire its medium and
   use host recovery. If a decision write was uncertain, inspect the actual
   selector and boot outcome before reconciling the store. Quarantine a
   damaged plan or disagreement and preserve the authenticated checkpoint.
   Do not retry from a stale copy or infer health from a token alone.

Host tests exercise 21 export interruption positions and a successful control,
decision write/sync failures, every prefix of attempt, health and recovery
blocks, authority rejection and cleanup. Both trial and fallback exercise
failed seeks, writes, flushes, short reads and mismatched readback through
the publication routine shared with firmware. Run the pending guest campaign from
the repository root with `cargo xtask build-release && python3 bootloader/guest_update.py`.
It uses the reference CPU and firmware with a disposable writable boot drive,
no NIC or data disk, signed test metadata and the same release binaries packed
at two release numbers. It checks legacy boot, host stop after the trial marker,
fallback and subsequent stable boot, operator confirmation, explicit recovery
and a truncated trial. The marker precedes kernel loading. The readiness
check is a lab signal, not an authenticated health service. The harness copies
files with mtools only while stopped. It cannot qualify live installation,
FAT power loss, hostile firmware or a physical device.
