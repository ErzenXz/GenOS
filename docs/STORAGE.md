# Persistent storage

GenOS 0.56 has a bounded persistent `/USER/` namespace, PCI controller discovery, conservative host repair, and explicit read-only recovery. Storage qualification and capacity growth remain open under roadmap S1/S2. QEMU attaches the dedicated 8 MiB `build/genos-data.img` disk to a PCI IDE controller. The kernel discovers the controller and GenOS partition, mounts the newest committed `GFS2` snapshot into the VFS, and synchronously commits successful Ring 3 mutations.

## Session volume

The VFS coordinator routes ordinary files under `/TMP` to a separate
boot-local pool after validating the pending process request. The existing
`/TMP/SESSION.TXT` seed remains read-only and visible to recovery. New session
entries belong to the running kernel and survive shell replacement. Reboot
discards them. GFS2 backup and recovery cover persistent files only.

The pool has 512 blocks of 4 KiB each, 1,024 file or directory records and a
1 MiB limit per file. Entries and block maps have separate static memory.
The 64-byte path and 128-byte transfer limits still apply. Writes can return
a short count at either quota. A nonempty write with zero capacity fails.
Truncation and deletion release blocks. Reads stop at the recorded length
and writes reject holes, including after block reuse.

Copy checks destination space before replacing a file. Within `/TMP` a
move reuses the source blocks. Moves between volumes are rejected. Copying
from `/TMP` to `/USER` requires a complete file within the persistent limit,
a writable mount and a successful snapshot commit. The session pool stays
available during persistent write quarantine.

## Persistent storage

The current ATA PIO path is a **legacy storage profile**. No VirtIO block
driver is selected or implemented. The [modern VirtIO network profile](VIRTIO_PROFILE.md)
does not change storage transport, flush semantics or qualify VirtIO block.

## Block device and partition

The host creates an MBR with signature `55 aa` and one type-`0x7f` partition beginning at LBA 64. Type `0x7e` selects explicit read-only recovery. The kernel reads sector zero through the block cache, scans all four MBR entries, validates the partition type, rejects integer overflow, and requires enough sectors for both filesystem generations before using any partition-relative address.

Boot emits `BLOCK_DEVICE_READY` and `PARTITION_DISCOVERED` only after these checks succeed. A missing or malformed partition produces `PERSISTENT_STORAGE_UNAVAILABLE`; temporary RAM storage and `/STORAGE.STATUS` remain available.

The kernel scans PCI configuration space for an IDE mass-storage function. Compatibility-mode controllers use the standard primary-channel ports; native-mode controllers derive I/O and control registers from BAR0 and BAR1. PCI I/O space is enabled before ATA commands are issued. QEMU requires `PCI_STORAGE_CONTROLLER_READY` before the mount can pass.

## Write-back cache

`PersistentFs` owns an eight-entry sector cache. Each entry records its LBA, 512 data bytes, validity, dirty state, and recency age. Reads hit an exact LBA or replace the least-recently-used entry. Dirty eviction writes the old sector before reuse. A flush writes every dirty entry and issues ATA cache flush command `0xe7`.

Partition discovery deliberately rereads the MBR through the cache and requires identical bytes, producing `BLOCK_CACHE_HIT_OK`. Snapshot commits exercise dirty eviction and explicit flushes. `BLOCK_CACHE_STATS` reports hits, misses, and writebacks for QEMU evidence.

## GFS2 snapshot format

The partition reserves two 40-sector, 20 KiB snapshot slots. Each slot contains:

- magic `GFS2` and format version `3` or `4`;
- a bounded entry count and commit byte `0xa5`;
- a 64-bit generation and 32-bit used length;
- a checksum field and reserved header bytes;
- ordered file or directory entries with kind, path length, data length, UTF-8 `/USER/` path, and bounded data;
- a 32-bit FNV-1a checksum over the complete slot with the checksum field treated as zero.

The decoder rejects unknown versions, missing commits, invalid checksums, truncated entries, invalid kinds, directory payloads, invalid UTF-8, duplicate paths, paths outside `/USER/`, and inconsistent used lengths. Directory entries remain in VFS insertion order so parents mount before descendants.

### Persistent file capacity

The standard 8 MiB data image supports **1 MiB per file and 2 MiB total**
under `/USER`. The kernel still shares 32 VFS nodes across directories,
system files and user files. Complete paths take up to 64 bytes. Use `space`
to read current payload and node capacity. It measures logical capacity,
which can remain positive on a read-only mount.

GFS2 starts with v3 records while the namespace fits 8 KiB per file and 17 KiB
in total. Larger saves use v4 automatically on a partition of at least
8,273 sectors. Smaller partitions continue with v3 limits. No reformat
is required. Keep a full offline disk copy before changing kernels.

On first growth the kernel rereads the selected v3 snapshot, publishes the
same generation as v4 in the opposite slot, checks it from disk, then repeats
for the original slot. Only then does it publish the mutation as the next
generation. This costs two extra three-flush publications and readbacks once.
An interruption leaves a complete old or new generation. Tied copies have the
same contents. Selection and retry use the normal mount path. Shrinking a v4
volume keeps v4 on disk. A v3-only kernel cannot select a stale inline slot
after this transition. Previously mixed images can still have a stale v3 slot
until the next successful save. Use `upgrade-gfs2` for a separate safe copy.

Host tests interrupt each migration write and flush and inject a lost page.
The guest probe (`python3 tools/test_recovery_transfer.py --case upgrade`) passes
in the [reference guest boots](VERIFICATION.md#december-27-reference-boots).

| Relative sectors | Purpose |
| --- | --- |
| 0 | Reserved |
| 1–40 and 41–80 | The two checksummed 20 KiB records |
| 81–4176 | Slot 0 payload, up to 2 MiB |
| 4177–8272 | Slot 1 payload, up to 2 MiB |

V4 stores paths and kinds in the usual order with zero inline lengths.
Little-endian 32-bit lengths start at byte 3072. File bytes follow entry
order in the corresponding payload area. FNV-1a digests at byte 4096
cover consecutive 4096-byte pages, including only live bytes of the last
page. The record checksum protects both tables. This detects accidental
damage and provides no authentication against a malicious writer.

The kernel reserves just over 10 MiB of static backing for live data,
rollback, recovery and two slot caches. A cold save fills the target.
Later saves compare exact bytes and rewrite changed pages. The destination
record is invalidated and flushed first. A second flush orders payload
and metadata before publication. A final flush acknowledges the new header.
A failed write invalidates the target cache and quarantines the mount.
Selection verifies all referenced data before comparing generations.
Truncation reclaims logical space without erasing old disk sectors.

The offline inspector, manifest export, raw backup, read-only restore and repair tools read v4. Repair
copies the chosen slot's live payload to the other region and verifies
both records. [Serial transfer](SERIAL_RECOVERY.md#guest-snapshot-backup-restore-and-repair)
uses a separate static 20 KiB + 2 MiB buffer. Host tests cover full-capacity
restore and interrupted payload writes. The full serial guest probe
(`python3 tools/test_recovery_transfer.py --case large --timeout 3600`) passes in the
[reference guest boots](VERIFICATION.md#december-27-reference-boots).

The host tests `large_volume_migrates_reopens_and_reclaims_two_mib` and
`large_volume_faults_and_corruption_never_publish_a_mixed_generation` use
the kernel's sector interface with a simulated disk. The separate
`extended_image_repair_copies_and_verifies_external_payload` test covers
offline recovery. Guest verification of this revision remains open.

## Commit and recovery

Every successful file creation, write, truncate, directory creation, or removal below `/USER/` follows this sequence:

1. Capture the pre-mutation VFS in a kernel-owned rollback buffer.
2. Apply the mutation to the mounted VFS.
3. Select the slot opposite the active generation.
4. Write and flush an uncommitted destination header, invalidating any old generation there.
5. Write and flush every payload sector.
6. Rewrite and flush the first sector with the commit byte and checksum.
7. Return success to Ring 3 only after the commit completes.

The kernel distinguishes these outcomes:

| Outcome | RAM visible to running applications | Media after a fresh mount |
| --- | --- | --- |
| Committed | New snapshot; the operation returns success | New snapshot, assuming the device honors successful flushes |
| Rejected before I/O | Pre-mutation snapshot; the operation returns failure | Unchanged by this attempt |
| Device failure before publication | Pre-mutation snapshot; persistent volume becomes read-only | Prior active generation remains authoritative under the ordering assumptions |
| Unknown publication outcome | Pre-mutation snapshot; persistent volume becomes read-only | Either complete old or complete new generation; the failed operation is never acknowledged as durable |

A failure becomes **unknown** once the final committed header is about to enter
the cache/write path. The header or its final flush may have reached media before
a write error, timeout, or lost completion is reported. Rolling back RAM cannot
undo that publication.

Every write/flush failure quarantines the mounted volume for the remainder of the
boot. The cache discards all entries without writing them back. The active-slot
and generation counters retain their last acknowledged values. Existing writable
handles, new writable/manage opens, and namespace mutations are denied before
changing the VFS, and an attempted internal retry also performs no device I/O.
Unavailable storage likewise denies persistent mutations; it cannot silently
acknowledge `/USER/` changes as durable RAM-only writes.

Reads continue from the last acknowledged RAM snapshot, including through
already-open handles. The failed mutation returns the existing syscall failure
value; no ABI or disk-format version changes. The kernel restores RAM **before**
replacing `/STORAGE.STATUS` with the read-only diagnostic. Failed first-volume
creation removes its unacknowledged seed files from RAM. Temporary session files
remain readable.

The validation shell accepts both complete quarantine records (`commit=not-published`
and `commit=unknown`) separately from the short legacy read-only record. It checks
persistent write/manage and namespace denial while keeping session RAM files
readable. Quarantine may retain acknowledged files or leave a failed fresh volume
empty; it does not imply a successfully created seed file. Unknown, incomplete or
inconsistent diagnostic records are rejected. The report grants no authority.

`python3 tools/test_storage_startup.py` archives clean committed source, injects
one device write error in `AtaIo::write`, and runs the production serial-input
validation with a fresh data image. Commit/quarantine logic and the shell are
unchanged by the fixture. It requires exactly one ordered failure/quarantine,
mutation-denial, RAM-readability and shell-ready proof, rejects durable success or
faults, and retains the runner's image/source/environment hashes and fresh serial
nonce in `build/storage-startup-evidence/`. This covers failed fresh-volume creation;
it does not reproduce or fix the cause of a physical ATA timeout.

The shell-independent [serial recovery console](SERIAL_RECOVERY.md) now offers
`mount readonly`: it discards cache without replay, rereads existing media and
atomically replaces persistent RAM files only after full validation. Writes stay
denied; this does not retry a commit, repair media or acknowledge durability.
There is no writable remount. After the irreversible serial-recovery handoff,
separate one-use local-console grants admit logical snapshot restore or conservative
alternate-slot repair through the same publication barriers. Both freshly enforce
physical read-only partition policy, require one valid source snapshot, preserve
prior RAM on failure and leave ordinary writes sealed. Recovery failures report
`view=retained-ram`, which does not label recovered-but-unacknowledged bytes as
acknowledged. Successful restore/repair installs a read-only namespace; see the
[protocol and retained C4 evidence](SERIAL_RECOVERY.md#guest-snapshot-backup-restore-and-repair).
ATA command admission permits a latched error from a completed command only when
the device is nonbusy/ready with no pending data or device fault. New command data
and completion phases still reject errors; failed flush grants no acknowledgement.
A fresh boot
with a reset/quiescent device discards the old kernel cache, reads the slots again,
and selects the highest valid generation. This can reveal a complete mutation
whose earlier caller received failure. Applications must inspect the recovered
state before retrying a non-idempotent operation. A damaged newer generation
produces `PERSISTENT_STORAGE_RECOVERED_TORN_WRITE`; a later successful mutation
overwrites and repairs the damaged slot. A failure during that replacement
quarantines the new mount again.

Commits are synchronous and bounded by ATA polling limits. There is no cancellation
point after a mutation enters the commit path; a missing caller acknowledgement
cannot be interpreted as proof that the mutation was absent from disk.

## Commit fault evidence and device assumptions

`cargo test -p kernel --lib storage_under_test` compiles the production storage,
cache, admission, mount and ATA completion code against injected I/O. Eighteen
host tests include the original final-flush ambiguity and 25 torn-sector cases,
176 failed fresh-volume creation points, failed-read cache replacement, eight
unreadable-device configurations, ATA error
and timeout phases, and the following retained recovery corpus:

| Fault family | Retained images |
| --- | ---: |
| Error before/after every one of 41 writes and three flushes, writeback/writethrough | 176 |
| Every partial flush cut in forward, reverse and two rotated sector orders | 176 |
| One silently lost write or dishonest successful flush at each operation | 44 |
| Header/payload/padding corruption in either or both generations | 21 |
| Error at every first repair operation, then another failure at each repair barrier/publication | 176 |
| Full namespace/counters, case-insensitive paths, malformed semantic entries, equal generations | 13 |
| **Total independently compared images** | **606** |

Run `python3 tools/test_storage_faults.py` to retain these raw disposable images
and each actual production mount result under `build/storage-fault-evidence/`.
The script runs `cargo xtask check-storage-corpus DIRECTORY`, whose host parser
shares no decoder/checksum implementation with the kernel. It compares selected
slot/generation and every path, kind and exact payload. An empty corpus, missing
expected result, disagreement, source change or test failure fails the campaign.
The manifest records source identity (including dirty status), commands, logs,
and hashes for every image/result; dirty development evidence is not a committed
reference qualification. Neither command opens the normal user volume.

The mount path preserves unreadable or nonblank-invalid media without issuing
writes. A partial failed device read cannot overwrite a still-valid cached
sector. Snapshot admission includes bounded canonical paths, payload sizes,
unique case-insensitive names and parent-before-child ordering, so malformed
newer metadata cannot hide a usable older generation. Tied valid generations
select slot zero deterministically in guest and host. The encoder canonicalizes
the case-insensitive persistent prefix to `/USER/`, preserving filename spelling.
Completely readable, all-zero slots in a valid writable provisioned partition
remain the existing fresh-volume creation signal; the format cannot distinguish
that state from an external tool deliberately zeroing both slots.

A successful flush must persist all preceding accepted writes; distinct sectors
may reorder within that interval. The failed operation may have reached any
modeled prefix/subset of media. Power loss discards the volatile queue. Writes
cannot damage unrelated sectors. The previous active slot therefore survives a
failed replacement, including a second failed repair. Detected I/O failure
quarantines writes, rolls RAM back and discards dirty cache entries.

The silent-loss cases deliberately violate that contract: a caller can receive
success yet remount the old state when a device lies about completion. The
modeled corrupt/torn slot is rejected, never combined with the other slot.
This demonstrates a limitation, not durability on dishonest media. FNV-1a is
not collision-free or adversarial integrity. Arbitrary cross-sector damage,
controller reset, physical power-loss behavior, device firmware and checksum
collisions remain outside the qualified reference model.

### Seeded recovery schedules (F6.4)

`python3 tools/test_storage_schedules.py --seed 0 --cases 64` runs versioned
`splitmix64-v1` schedules through the production cache, commit, snapshot rollback
and mount paths. Each seed starts with a damaged inactive generation, fails a
repair write or flush, cuts power, fails two selected-snapshot recovery reads
after partially filling the device output, fails another repair, then completes
a repair and verifies its acknowledged snapshot after another power cut.
The generated failures include before/after errors, torn sectors, and partial
flushes with reversed/rotated write order in writeback or writethrough mode.
This is a host device model; it does not inject ATA controller resets or real
physical power loss.

Each failed commit must roll RAM back exactly once, discard its cache, preserve
the acknowledged generation counters and reject repeated mutations without I/O.
Failed recovery reads must expose no partial persistent namespace, leave media
unchanged and preserve session files. Two failed mount attempts are the bounded
recovery budget in this fixture, not an automatic retry policy in the kernel.
The final successful repair must drain volatile writes and dirty cache entries
before the next power cut. Recovered contents must be a complete old or new
snapshot, including unrelated persistent and session files.

The runner retains a manifest, resolved schedules, executed read/write/flush
traces and three raw image/result pairs per seed in
`build/storage-schedule-evidence/`. The independent host decoder must agree with
every recovered namespace. Missing/extra artifacts, invalid seed/count, command
failure, timeout or source mutation fail the runner. Failed test traces and the
single-seed replay command are retained too. The manifest identifies the commit,
dirty status, source/artifact hashes, generator, environment and commands.
Replay on that source with the manifest's command; `--seed 0xffffffffffffffff
--cases 2` also exercises wrapping to seed zero. Seeds are unsigned 64-bit values;
case counts are bounded to 1–4096, defaulting to 64 consecutive seeds. Direct
host tests accept decimal `GENOS_STORAGE_SCHEDULE_SEED` and
`GENOS_STORAGE_SCHEDULE_CASES`. Fixed seed zero's resolved schedule and the
boundary seeds' identical operation traces guard replay compatibility. No new
production counterexample was found in the initial 64-seed development run.

The completed [F6.4 checklist](FAULT_SCHEDULES.md) includes allocation, user-copy,
cancellation, packet, IRQ, reset and cross-subsystem schedules. Clean `dbf9372`
passed the 64-seed campaign plus the two-case wrapping replay: 198 image/result
checks agree with the independent decoder. Manifests, schedules, traces, expected
results and losslessly encoded raw images are tracked under
[`evidence/f6.4/`](evidence/f6.4/); the checklist includes reconstruction and replay.
The complete committed-source system suite also passed. The cross-subsystem
fixture transfers a snapshot through bounded streams with failed copies and
canceled waits, then fails two real recovery publications before success and
retry-budget exhaustion across all 44 write/flush boundaries in both cache modes.
There is no ABI, on-disk format or release-boot behavior change. Reverting this
test-only slice removes the seeded lane without changing existing media.

### ATA and host-cache contract

The reference path uses one selected master, 512-byte LBA28 PIO transfers and
ATA `FLUSH CACHE` (`0xe7`), with an eight-sector guest cache and QEMU
`cache=writeback`. It does not issue FUA, NCQ or DMA. Polling mode suppresses ATA
interrupts; four alternate-status PIO reads settle device selection, command
submission and transfer completion. Under the supported ATA timing contract,
four register cycles exceed the required 400 ns before command-status sampling.
The flush proof specifically rejects stale pre-command idle status, BSY with
stale error bits, unexpected DRQ, ERR, DF, absent-device status and exhausted
poll budgets. Successful read transfers also check final completion before
publishing bytes to cache.

The driver allows 1,000,000 status samples per phase. After each burst of
1,024 pending completion samples, it pauses for up to 4,000,000 timestamp cycles
or 65,536 spins, whichever comes first. This gives delayed backing I/O time to
complete even before timer interrupts run. It issues each command once, checks
errors on every sample and still requires an explicit completion status. The
cycle budget makes no wall-clock guarantee. ATA permits flushes longer than
30 seconds, so this reference-only
poll budget may reject a functioning slow physical device. An error or timeout
never becomes durable success. IDENTIFY-based device/capacity negotiation and
physical-controller timing qualification remain unsupported. The relevant
non-data protocol and flush semantics are in [ATA-6 draft, sections 8.12 and
9.4](https://www.read.seas.harvard.edu/~kohler/class/04f-aos/ref/hardware/ATA-d1410r3a.pdf).

QEMU writeback caching requires the guest to issue flushes; QEMU process exit
alone does not establish that host/device caches survived real power loss.
The host filesystem, drive firmware and flush implementation remain trusted.
See [QEMU drive cache semantics](https://www.qemu.org/docs/master/system/invocation.html).

### Cancellation and visibility audit

`RuntimeCoordinator::complete_vfs_request` validates the exact pending request
identity with `ManagedProcessManager::vfs_request_active` before any VFS mutation.
Kill/reap clears pending requests and invalidates that identity; the existing
`USER_ROLLBACK_CANCELLATION_OK` Ring 3 validation probe kills a queued writable
open and checks that it cannot remain active. Every mutation variant follows
the same pre-mutation gate. Denied/stale requests perform no snapshot I/O.

Once that gate admits a mutation, one BSP owns the coordinator and storage.
The function neither schedules another application nor accepts cancellation
between RAM mutation, synchronous commit, rollback and completion publication.
Interrupt handlers do not inspect/mutate VFS or storage. Thus applications see
one complete RAM state, even though the coordinator temporarily holds a mutated
candidate. Successful completion follows final flush; failure restores the
prior RAM state before exposing its read-only status. Close/exit/kill may run
afterward but cannot undo a committed mutation. Losing its acknowledgement
permits old or new state on remount and is not an idempotency guarantee.
There is no asynchronous storage cancellation API; future yielding I/O must
replace this ownership contract before adding cancellation points.

## Ring 3 durability proof

On a fresh disk, `SHELL.ELF` creates `/USER/SHELL.TXT`, truncates it, writes two chunks, closes it, reopens it read-only, and verifies the exact bytes `Ring 3 shell file mutation is ready.`. The first QEMU boot requires `USER_DURABLE_WRITE_OK` and the host inspector independently verifies the file in the newest raw snapshot.

The next boot mounts that snapshot. Before rewriting anything, the shell opens `/USER/SHELL.TXT` read-only and verifies the exact prior bytes, producing `USER_DURABLE_RESTORE_OK`. It then repeats its mutation-capability proof and preserves the same contents.

## Application-visible state

The kernel publishes read-only `/STORAGE.STATUS` with `state=healthy`, `state=recovered`, `state=readonly`, or `state=error`. A quarantined volume publishes additional newline-separated fields: `commit=not-published` or `commit=unknown`, `view=last-acknowledged`, and `recovery=remount`. Read it with `cat /STORAGE.STATUS`. The Ring 3 shell reads the status through its normal capability-scoped VFS path. In read-only recovery it verifies the durable file, then proves both write-file and namespace-management capabilities are denied before mutation. When both slots are corrupt, QEMU requires `USER_STORAGE_FAILURE_VISIBLE_OK` and `USER_STORAGE_UNAVAILABLE_MUTATION_DENIED_OK`: persistent mutations must fail, `/USER` must remain empty, and the exact `/TMP/SESSION.TXT` contents must remain readable.

## Host inspection and QEMU contract

`cargo xtask inspect-data` independently parses the MBR and both `GFS2` slots. It prints each valid generation and every file or directory. `cargo xtask repair-data` repairs only an image with exactly one valid snapshot: it copies that trusted snapshot to the alternate slot, increments the generation, recalculates the checksum, writes a separate temporary image in the same directory, syncs and independently reads it back, then atomically renames it over the offline original and syncs the parent directory. Six injected publication failures, each followed by another repair attempt, prove that preparation failures preserve the original bytes and post-rename failures expose a complete repaired image. A post-rename error is an uncertain host acknowledgement; inspect before retrying. This contract requires exclusive offline access and a host filesystem with atomic same-directory rename and meaningful sync. Host repair never truncates the original image. Healthy images are unchanged. If no valid snapshot exists, repair refuses to write rather than discarding or inventing metadata.

The storage sub-suite within `cargo xtask test` performs six boots:

1. Create the partitioned filesystem, commit a Ring 3-created file, and inspect it from the host.
2. Restore that file, complete the full runtime smoke suite, reach `GENOS_READY`, and remain interrupt-responsive.
3. Boot again with host stdin/stdout attached to COM1, send `uname`, and require the Ring 3 response after `SERIAL_RX_OK`.
4. Boot a copied type-`0x7e` image, restore the durable file, and prove persistent mutations are denied while RAM data remains readable.
5. Inject a checksum-invalid newer generation, independently repair a copy, then boot the damaged original, recover the older generation, and prove a later mutation repairs the alternate slot.
6. Boot an image with a valid MBR but both slots corrupt, surface the storage error to Ring 3, and prove temporary RAM storage still works.

The format has no allocation bitmap or incremental metadata journal. Each mutation commits a complete record. V4 reuses unchanged pages within each slot. Useful capacity and recovery guarantees are required by S2/C5; allocation bitmaps,
extents, journaling and other commit mechanisms remain alternatives under the S2.1
design decision. The original milestone and current fault model do not establish general filesystem
reliability; physical-device qualification and fault behaviors outside the declared block contract remain open. The retained production-seam corpus supplies bounded corruption, lost/reordered-sector and independent host-checker evidence.

## Host-tool volume preservation (GenOS 0.55)

`build/genos-data.img` is the normal user's persistent volume. Builds create it only when it is absent; an unreadable or invalid existing image produces an error and is preserved for explicit recovery. `make test`, network/SDK tests, and benchmarks use separate disposable images. Storage corruption, repair, and read-only tests never target the normal volume. `make clean` removes generated artifacts while retaining `genos-data.img`. Deleting the user volume is an explicit manual reset, not a build/test side effect. Host regression tests check corrupt-image preservation and clean behavior.

ATA fallback polling now treats status bits as valid only after BSY clears and requires DRQ to match the current data/completion phase. Host tests exercise these transitions; command failures report phase, status, and the device error register, while exhausted poll budgets produce a distinct timeout diagnostic. `cargo xtask test-serial` isolates the native serial-boot gate.

## Offline GFS2 backup/export and read-only restore (S2.3)

Stop the guest and every writer to the source image before using these commands.
Use a trusted destination directory with exclusive ownership during transfer:

```sh
cargo xtask backup-data build/genos-data.img build/saved-gfs2.img
cargo xtask export-data build/saved-gfs2.img build/exported-gfs2.img
cargo xtask restore-data build/saved-gfs2.img build/recovery-gfs2.img
```

`backup-data` and `export-data` are aliases for a whole-image raw export. They
require a regular, sector-aligned image no larger than 8 MiB with a valid MBR
partition and at least one independently decoded GFS2 v3 or v4 snapshot. They preserve
every byte, including inactive/corrupt slots, generations and unrelated sectors.
This is a backup of the recovered snapshot available offline; it cannot infer
which mutations a prior guest acknowledged. Unknown versions and images with no
valid snapshot are refused. There is no automatic repair or format conversion.

`restore-data` copies the same bytes into a **new** image, changing only the
selected valid GenOS partition's type to `0x7e` for read-only recovery. The source
backup stays unchanged. Choose this image explicitly in the existing VM disk
configuration for recovery inspection. The command does not activate an image,
change the normal volume, reset counters, or grant writable access. Restore
refuses MBR layouts where current host and guest partition selection differ.
Current GFS2 filename policy (bounded case-insensitive ASCII paths with spelling preserved),
entry kinds, directory order and exact payloads survive. No host directory tree
is extracted, and no timestamps, ownership or permissions are invented.

All three commands require two explicit paths and refuse any existing
destination, including symlinks and source aliases. A private same-directory
temporary file is written, synced, reopened, validated and compared byte-for-byte
before a hard link atomically publishes the new name without replacing another
owner's file. The temporary name is removed and the parent directory synced
before success. This requires a host filesystem supporting same-directory hard
links and meaningful file/directory sync. Unix temporary images start with mode
`0600`; host file metadata is not part of the export format.

An error after publication reports uncertain acknowledgement: inspect the
destination before retrying, since a complete image may already exist. Errors
before publication leave no destination from this attempt. Ordinary failures
attempt to remove only the temporary file created by that attempt. Process loss
can leave `.genos-transfer-PID-SEQUENCE` files; they are never selected for
recovery, never promoted by a later command, and may be inspected/removed
explicitly while offline. Creation tries at most sixteen names before refusing
without deleting another owner's file. Retry with an existing destination
refuses to overwrite it.

`cargo test -p xtask storage_transfer` retains the regression implementation:
healthy/degraded/tied/max-generation snapshots, exact binary payloads and empty
files/directories, source preservation, invalid/oversized/partial-sector input,
existing and racing destination owners, symlinks/hard links/FIFOs, readback
corruption, temporary-name exhaustion and ordinary cleanup. Both transfer modes
exercise injected errors and actual child-process exit at all eight steps
(create, half-write, full-write, file sync, readback, publication, unlink and
directory sync), including a second interrupted attempt. Reopened results must
be absent before publication or exactly the expected complete image afterward,
with the same selected slot, generation and every path/kind/payload. A malformed
earlier MBR entry sharing the selected partition's LBA must not leave the valid
restored partition writable. These are host process-interruption tests, not a
physical power-cut model or new guest device qualification.

## Offline GFS2 conversion and recovery

Stop writers and keep the source. Use a fresh destination in a trusted
directory for each conversion.

```sh
cargo xtask upgrade-gfs2 SOURCE.img V4.img
cargo xtask downgrade-gfs2 V4.img V3.img
cargo xtask select-data SOURCE.img V4.img SELECTION
cargo xtask run-selected SELECTION
```

Each converter writes a new 8 MiB read-only image with two complete copies
of the recovered generation. Both slots must independently decode to the
original ordered entries. V4 uses external payloads even for short files,
so a v3-only reader has no stale inline slot to mount. V3 conversion
refuses files over 8192 bytes or totals over 17 KiB without truncation.
Conversion omits inactive history and unrelated sectors. Keep a raw backup.

Publication uses the backup tool's no-replace link and exact readback.
After interruption, ignore temporary names. If the final name is absent,
retry from the retained source. If present, validate it with `select-data`
before use. Failed selection leaves the prior record authoritative.
Use a new name to rebuild a damaged candidate. No converter changes the
normal boot disk. Guest boots of both conversions pass in
`python3 tools/test_storage_selection.py`.

## Versioned GFS2 recovery selection (S2.3 prerequisite)

[ADR-0022](adr/0022-versioned-gfs2-recovery-selection.md) records this bounded
interface and its compatibility/rollback decision.

Stop every guest/writer and retain exclusive ownership of the source, recovery
images and trusted selection directory throughout selection and the selected
boot. This is an offline single-operator interface; records are not authenticated.

```sh
cargo xtask restore-data SOURCE.img RECOVERY.img
cargo xtask select-data SOURCE.img RECOVERY.img SELECTION
cargo xtask run-selected SELECTION
```

`select-data` syncs the independently validated source/candidate files and their
parent directories, retains their canonical absolute paths and SHA-256 identities,
then compares every recovered entry's path, kind, length and payload in directory
order with the independent host GFS2 decoder. The candidate must select the same
partition in host and guest and already have read-only type `0x7e`. The source may
remain the original `0x7f` image; selection never modifies it. The v3-only format is
`GENOS-SELECTION 1`, `GFS2 3`, `features=0`, a nonzero monotonic revision, two
path/hash pairs and a 64-bit FNV-1a corruption checksum. When either recovered
generation is v4, `GENOS-SELECTION 2` uses `GFS2 SOURCE_VERSION TARGET_VERSION`
and checks both versions against the images. Recreate any old v1 record
incorrectly identifying a v4 image as v3 under a new name. Unknown versions/features,
missing/mismatched/corrupt images, differing recovered namespaces, paths over
4096 UTF-8 bytes, control characters, records over 8500 bytes and revision overflow
are refused. Checksums and image hashes do not authenticate an untrusted operator.

A private `0600` same-directory temporary record is written, file-synced, reopened
and compared exactly before publication. First publication uses a no-replace hard
link; an update revalidates the existing record and atomically renames over it.
Updates retain the exact original source identity. An observed changed record is
refused, but the read/compare/rename sequence is not compare-and-swap: exclusive
offline directory ownership is required. The parent directory is synced before
success. Preparation failures preserve the old authority (or absence); errors
after publication report uncertain acknowledgement and require inspection before
retrying. Ordinary errors clean up only their owned temporary file. Process loss
may leave `.genos-selection-PID-SEQUENCE`; these files are never selected or
promoted. Creation tries sixteen names without removing collisions.

`run-selected` resolves only the explicit record, validates both retained images
before building and again immediately before QEMU startup, and attaches only the
candidate with a disposable `snapshot=on` overlay. QEMU IDE hard disks reject
a read-only block node; the overlay leaves the base image unchanged, while the
GenOS `0x7e` partition policy denies guest persistent writes. It neither creates nor opens the default data image.
Missing/corrupt authority fails closed; it never silently boots a fallback image.
Restoring the prior read-only GFS2 copy uses another explicit `select-data` call.
The normal `run` command retains its default-volume behavior. Unix launchers
replace themselves with QEMU so supervisory termination reaches the VM directly.

The host tests in `storage_selection.rs` exercise all eight before/after
publication checkpoints with ordinary failures and two actual child-process
exits, initial and replacement publication, exact old/new resolution, subsequent
reuse, every truncated/corrupted record byte, identity/namespace/version refusal,
revision/name exhaustion, special files, observed authority changes and cleanup.
`tools/test_storage_selection.py` exercises the actual `run-selected` CLI for
initial/update release boots, selected payload readback, write denial, unchanged
source/candidates, comma-containing image paths and changed-source refusal before
boot. It is part of `cargo xtask test` and requires committed source.

Selection changes no GFS2 bytes. Offline conversion and selection are
separate operations. Its process-loss tests assume a host
filesystem with atomic same-directory rename/hard links and meaningful sync; they
are not physical power-loss qualification. Reverting the tools leaves original
GFS2 images readable; retain records/images for explicit inspection.

### Offline namespace manifest and downgrade preflight (October 20)

[ADR-0024](adr/0024-offline-namespace-manifests.md) defines this comparison
artifact. Stop writers and use an exclusively owned offline image/directory:

```sh
cargo xtask manifest-data SOURCE.img NEW_MANIFEST
cargo xtask verify-data-manifest RECOVERED.img MANIFEST
cargo xtask check-gfs2-downgrade MANIFEST
```

`manifest-data` independently decodes GFS2 v3 and v4 through the host inspector, selects
its newest valid generation (slot zero on ties), and publishes every recovered
entry in its original order. Each record preserves path spelling, file/directory
kind, byte length and lowercase SHA-256 of exact file bytes, including binary and
empty files. Directories have length zero and hash `-`. The implicit `/USER` root
is omitted. `metadata=absent` describes GFS2's lack of persisted timestamps,
ownership and modes; none is synthesized from host file metadata.

The canonical UTF-8 envelope is `GENOS-NAMESPACE 1`, `policy=ascii-ci-v1`,
`metadata=absent`, `features=0`, decimal entry count, one space-separated
`F|D LENGTH HASH PATH` line per entry, then a 16-digit lowercase FNV-1a checksum
of all preceding bytes. Every line ends in a newline. Canonical re-encoding rejects
noncanonical numbers, extra/trailing bytes, corruption, partial records and
unknown versions, features, metadata or filename policies. The checksum is not
authentication. The manifest preserves namespace identity, not whole-image bytes,
generation, prior acknowledgement or selection authority.

The comparison envelope admits at most 384 KiB, 1024 entries, 255-byte complete
paths, 1 MiB per file and 32 MiB aggregate file data. These mirror ADR-0008's
candidate comparison budgets, not implemented filesystem capacities. Names stay
case-insensitive ASCII `[A-Za-z0-9._-]` with canonical `/USER/` prefixes, unique
paths and parents appearing before children. Files cannot be parents. Missing,
special and symlink manifest inputs are refused; reads are bounded even if a
file grows. Images still have the legacy inspector's 8 MiB input budget.

Publication reuses `storage_transfer.rs`'s same-directory create-new temporary,
file sync, parsed exact readback, no-replace hard link, unlink and directory sync.
A complete existing destination is never replaced. Unix mode starts at `0600`.
Ordinary errors clean up only the owned temporary. A post-publication error reports
uncertain acknowledgement; inspect before retrying. Process loss may leave
unselected `.genos-transfer-*` orphans. The shared sixteen-name creation budget
and atomic rename/link and meaningful sync assumptions remain unchanged.

`verify-data-manifest` reconstructs the recovered GFS2 namespace and requires exact
path/kind/order/length/hash equality. Unrelated image sectors or an inactive bad
slot do not change namespace identity. `check-gfs2-downgrade` performs a **preflight
only**, without writing an image: it reports every entry over 64 path bytes or 8192
file bytes, each entry beyond the 30-entry persistent budget, and any
aggregate payload above 17 KiB. An empty
namespace is refused because GFS2 v3 rejects zero-entry snapshots. Parser refusal
precedes preflight for unsupported kinds/metadata, ambiguous names or malformed
namespaces. No entry is truncated or dropped. Passing preflight does not prove
new-provider extraction, conversion, reopened media or guest compatibility.

`cargo test -p xtask storage_manifest` retains ten tests (including its child
helper): all-byte corruption/truncation; strict policy/metadata refusal; exact and
over-budget namespaces; payload/path/kind/order/length mismatch; max-generation
ties; eight publication I/O checkpoints; 16 child-process cuts across those
checkpoints, retry and orphan preservation; source/destination preservation and
ordinary cleanup. Existing shared transfer tests retain temporary-name exhaustion,
racing destinations and corrupt readback coverage. `python3
tools/test_storage_manifest.py` exercises the actual CLI and an independently
encoded binary/empty/directory fixture, and enumerates every refusal reason for
32 synthetic oversized entries. The complete `cargo xtask test` includes this CLI
harness. Synthetic growth manifests supply no new-provider execution evidence.

At this October 20 slice, a new-provider importer, independent target decoder,
richer persisted metadata and target activation remained missing. The
[October 26 importer](#offline-littlefs-import-candidates-october-26) now supplies
bounded separate-image conversion; the other qualifications remain open. This slice makes
the source comparison artifact and bounds preflight concrete; it does not close
S2.3 or mark the missing provider as an external blocker.

## S2.3 acceptance checklist

The checklist covers the full roadmap item and the remaining criteria from its
previous Partial note. Reference GFS2 limits are 1 MiB files, 32 RAM nodes and
64-byte complete paths. Retained test implementations are linked below; fresh
committed-source execution results are recorded separately in the close-out
execution record. Earlier `build/` paths in C2/C4 documents are historical and are
not assumed to exist in this worktree.

| Criterion | Implementation and evidence | Status / remaining acceptance |
| --- | --- | --- |
| Atomic replacement/rename, including guest syscall and authority integration | `kernel/src/vfs.rs::rename_file`, `file_tool_command.rs`, `file_tool_command_tests.rs`, `file_tool_probe.rs`; [C2 contract](FILE_TOOLS.md#acceptance-checklist-and-retained-evidence). Full namespace, old/new remount, failed-acknowledgement RAM rollback, scope/stale-handle denial, revocation, cancellation and cleanup are exercised by retained host/guest tests. | Implemented for bounded files; directory rename is not advertised. New-provider full-volume replacement remains part of its qualification. |
| Metadata and filename policy | `path_policy.rs` and tests; `VfsNode`, `vfs_snapshot.rs`; `storage_transfer` exact decoded entry equality; versioned `storage_manifest` explicitly records absent metadata and rejects unknown metadata profiles. Case-insensitive ASCII `[A-Za-z0-9._-]`, preserved spelling, canonical paths, directory/file kind, byte length and ordering are defined and preserved. | Partial: no persisted timestamps, ownership, mode or richer metadata model; define/version it with the selected provider and test roundtrip/refusal before closing. |
| Backup/export/restore and authority | `storage_transfer` host tests and [offline contract](#offline-gfs2-backupexport-and-read-only-restore-s23); [C4 protocol](SERIAL_RECOVERY.md#guest-snapshot-backup-restore-and-repair) with `storage_recovery_tests.rs`, `tools/test_recovery_transfer.py` and independent serial decoder. | Implemented for GFS2: exact raw export, separate read-only restore, local one-use guest authority, upload abort/exhaustion/cleanup and old/new recovery. Repeat on new provider. |
| Versioned format migration, independent comparison and retained source | [ADR-0008](adr/0008-bounded-littlefs-growth.md#migration-downgrade-and-rollback) requires a separately identified littlefs volume/envelope and complete path/kind/length/hash manifest after import/reopen. GFS2 recovery selection supplies version/refusal/identity checks; `storage_manifest.rs` and `tools/test_storage_manifest.py` supply retained source path/kind/order/length/SHA-256 manifests and bounded comparison. | Partial: source manifests and the [offline candidate importer](#offline-littlefs-import-candidates-october-26) implement a versioned envelope, cross-format population, source identity retention, exact read-only target comparison and importer quota/unsupported-entry refusal. Target reopen shares the pinned decoder; independent target decoding/manifests, richer metadata and broader retained migrated-media fault campaigns remain open. This is missing implementation, not an external blocker. |
| Interrupted migration activation/selection and recovery | `storage_selection.rs` eight-checkpoint initial/update failure and repeated process-loss tests, actual `run-selected` release-boot harness; missing/corrupt/partial/mismatched records fail closed. | Partial: selection evidence is GFS2-to-GFS2 only. The offline littlefs importer now repeats process loss before/after candidate publication and device errors during conversion, with no activation. New-provider selected guest boot, interrupted activation and second recovery failure remain open. |
| Old GFS2 read-only access and downgrade | Existing `0x7e` guest mount, raw restore, serial recovery and selector candidate policy retain old data without conversion or default-image mutation. | Legacy access and manifest bounds preflight implemented: `downgrade_reports_all_unrepresentable_entries_and_all_reasons_without_conversion` and the CLI harness enumerate oversized paths/files/entries without mutation. Offline downgrade reads verified littlefs candidates and writes separate v3 images within legacy bounds. Modified provider volumes and richer metadata remain unsupported. |
| Physical power-loss qualification named by prior Partial note | Host process exits, production block callback faults and modeled torn/reordered/lost writes remain separate from physical cuts, as required by [S1 storage contract](#ata-and-host-cache-contract). | External dependency: physical device/controller/cache identity, controllable power-cut fixture and retained repeated-cut/flush evidence; unavailable in this VM-only worktree. This does not excuse missing provider/importer code. |

## October 20 S2.3 close-out execution record

The complete `cargo xtask test` passed on clean
`b43319cb86f6c1768aeb2ca4e17b32c6545ee3d5`: 28 ABI, 543 kernel, 56 shell and
93 xtask host tests, all 52 protection probes and the full VM/workflow gate.
The nine new selection tests include 32 child-process cuts across initial/update
publication, followed by recovery/reuse. No existing test or budget was removed.

Fresh `python3 tools/test_storage_faults.py` on the same clean commit passed
2,361 independently decoded images, including 1,560 file-tool cases. New native
initial/update selected-image release boots passed with the matching
`genos-q35-tcg-v4` profile: exact payload readback, persistent write denial,
unchanged source/candidate hashes and changed-source refusal before boot. Full
normal debug/release file-tool workflows, production authority markers,
read-only mounts and all four guest backup/restore cases also passed afresh.

The [tracked evidence index](evidence/s23/index.json) maps exact paths and hashes:

- `evidence/s23/full-test.txt`: complete committed-source gate output.
- `evidence/s23/selection/`: native selector manifest and both boot transcripts.
- `evidence/s23/storage-faults/`: independent comparison output and complete
  generated-corpus hash manifest.
- `evidence/s23/{normal-debug,release,validation-create,validation-read-only}/`:
  file tools, authority/revocation/cancellation markers and old read-only access.
- `evidence/s23/guest-transfer/`: roundtrip, failed-flush, failed-repair and
  host-stop manifests, independently decoded captures and serial transcripts.

Raw generated disk images/build output were removed after qualification to meet
the workspace disk policy. Text evidence and reproducible test implementations
remain tracked; no claim of retained binary media is made. Formatting, xtask
strict Clippy and Markdown links pass. The final documentation/evidence commit
changes no implementation from the tested source.

S2.3 remains **Partial**, with every still-open criterion listed above. The new
provider/importer and richer metadata are missing code, not an unavailable
external dependency. Physical power-loss qualification additionally requires the
named device/controller/power-cut fixture; no physical result is claimed.

### October 21 namespace-manifest execution record

The complete `cargo xtask test` passed on clean implementation commit
`696b4e837f6c031a6172149daad23fda5c42ad33`, with clean source before and after.
Its host portion passed 32 ABI, 22 bootloader, 602 kernel, 56 shell and 103 xtask
tests. The ten manifest tests include 16 child-process cuts. The actual CLI
harness passed its independently encoded binary/empty/directory fixture and every
refusal for 32 synthetic oversized entries. All 188 CPU mapping-access cases
across four feature profiles, selected-image boots, normal debug/release,
recovery, four guest backup/restore cases, session recovery, scripting, pipelines,
power and console workflows passed. No test or budget was weakened.

The first full attempt expired at the unchanged 30,000 ms no-HTTP network
validation deadline: ready at 28,609 ms, challenge issued and answered, settling
window incomplete. The unchanged retry passed that phase with ready at 26,796 ms
and completion at 28,081 ms. Both attempt outputs and failure/retry manifests are
retained. These are local TCG deadline observations, not performance or physical
power-loss qualification. The successful harness elapsed record is 2,995.060 s;
it does not establish a soak criterion.

The [namespace evidence index](evidence/s23-manifests/index.json) retains exact
source/artifact hashes and maps:

- [Complete passing gate](evidence/s23-manifests/full-test.txt) and
  [clean-source result](evidence/s23-manifests/run.json).
- [First attempt](evidence/s23-manifests/full-test-attempt1.txt), its exact
  [failed manifest](evidence/s23-manifests/deadline-failure-manifest.txt),
  [serial output](evidence/s23-manifests/deadline-failure-serial.txt) and
  [unchanged retry manifest](evidence/s23-manifests/deadline-retry-manifest.txt).
- [Canonical source namespace fixture](evidence/s23-manifests/namespace.txt),
  [actual CLI transcript](evidence/s23-manifests/fixture-commands.txt) and
  [all downgrade-bound refusals](evidence/s23-manifests/downgrade-refusals.txt).
  Raw fixture image bytes are reproducible from the retained source/hash, not bundled.
- [284 original workflow manifest texts and hashes](evidence/s23-manifests/workflow-manifests.json),
  including both attempts and aggregate/individual CPU records. These are not 284
  independent workflows; underlying serial logs and raw disk images are not bundled
  except the failed network serial transcript named above.

Targeted storage tests (30 passed), strict xtask Clippy, formatting and Markdown
links also passed. The documentation/evidence follow-up changes no executable
source. Generated Cargo/image output is removed after retention. S2.3 remains
**Partial**: the new provider/envelope/importer, independent target manifests,
richer persisted metadata, actual migration/activation/downgrade and physical-cut
qualification remain open as listed in the acceptance checklist.

## Bounded file-stream quota slice (S2.2)

The existing file-handle write path now accepts the largest prefix fitting the
1 MiB per-file and 2 MiB shared quotas. A three-byte write at offset 1048574
with sufficient shared capacity returns
2 and writes only its first two bytes. A subsequent nonempty write at offset
1048576 fails with no mutation. At the VFS layer a zero-length write at a valid
offset returns zero. Empty handle reads/writes also return zero after checking
the exact regular-file authority and corresponding right. They ignore the
buffer address, preserve offset/observed size, and publish no pending request,
request ID, VFS mutation or device I/O, even at capacity or past a peer-truncated
EOF. Empty writes are not durability checkpoints, including on a quarantined
volume. Directory, wrong-rights, foreign and stale handles remain invalid.
Overwrites remain possible at capacity. Nonempty writes past EOF (including arithmetic
extremes) are rejected, so this does not create sparse files. Whole-file `write`
and `append` remain all-or-error. Reads already return the available prefix and
zero at EOF. Handle offsets advance only by the successfully acknowledged count.
Ordinary file reads use live bytes: another handle's extension can be read without
reopening. The cursor is not clamped to the open-time size, and another handle's
truncate does not rewind it. Reads extend the handle's observed size when they
advance beyond that cached size; this metadata is not a fresh filesystem stat.
Quota errors map to the existing generic ABI `Unavailable` result. Callers must
handle a positive short count: current shell helpers require a full count and
can report failure after a prefix has committed.

The quota is fixed and global in policy: 32 total VFS nodes including root and
system files, 1 MiB per file, 2 MiB per persistent volume and 64-byte paths. There is no
per-owner reservation or quota reporting ABI. Truncate reclaims logical file
capacity; remove reclaims a namespace slot. A replacement node starts empty.
Large records use separate payload regions and static rollback storage.
Compile-time checks bind the path policy, serialized length fields and worst-case
snapshot size to these quotas. File opens also require space in both the four-slot
per-process file table and twenty-slot unified registry before they can create a
file. Rejection at either handle budget performs no VFS mutation or snapshot I/O.
The process remains blocked until completion, so it cannot spend that capacity
on another syscall in between. There is no disk-format or ABI version change.

A positive persistent write count is returned only after the synchronous snapshot
commit succeeds. Commit failure returns failure, restores the acknowledged RAM
snapshot and quarantines the volume; recovery may select the complete prior or
prefix-mutated snapshot. Applications must inspect recovered state before retrying
an unacknowledged write, as specified in [CONTEXT.md](../CONTEXT.md).

Local regression commands are `cargo test -p kernel --lib vfs::tests` and
`cargo test -p kernel --lib storage_under_test`. The quota tests cover partial
writes, zero progress, empty writes, overwrite at capacity, invalid offsets and
node kinds, namespace exhaustion without corruption, and truncate/remove reuse.
The production storage seam tests successful short-write acknowledgement and all
44 device-operation failures before/after execution in both writeback and
writethrough modes (176 failures), with exact complete old/new payload checks
through power cut and remount and preservation of unrelated files. This is an
additional test, not an expansion of the retained 606-image corpus above.

The writable validation phases expect the synthetic fixture shape
`USER_FILE_QUOTA_STREAM_OK bytes=8193 large=1 handles=4 cleanup=complete`.
The guest probe writes 8190 bytes, crosses the v3 limit with three more
bytes, then checks the exact contents through a
reader opened while the file was empty. It checks independent offsets, repeated
EOF, truncate/reuse without rewinding a peer, stale-handle rejection and removal
of both fixture files. A fifth writable open must fail without creating its path;
closing a slot permits a subsequent explicit create. The host inspector rejects
leftover fixture files in the selected snapshot. Evidence-parser tests reject
omitted, forged, duplicated and wrong-phase quota proofs. These probes share
syscall setup to fit the unchanged eight-page executable/one-page data budgets.

S2.2 remains partial. Guest verification of 1 MiB files, 1024 durable entries,
255-byte complete paths, per-owner data/namespace budgets and
reference-VM memory/latency measurements remain open. The later
[optional pinned core](#pinned-growth-provider-core-october-20) has host capacity
tests, but does not change the mounted GFS2 layout. General bounded byte streams now have the separate
[C1 implementation and evidence](STREAMS.md#acceptance-checklist-and-retained-evidence). The host fault
model retains the existing device assumptions and is not physical power-loss
qualification. Reverting the earlier short-write change restores all-or-error
quota-boundary writes; existing disk images need no migration. Reverting the cursor/admission fixes
restores the repeated-read and failed-open creation defects covered by the guest
probe; it does not change the on-disk representation.

## S2.2 acceptance checklist

**Partial, implemented with local evidence only for the checked rows.** This
checklist enumerates the complete S2.2 roadmap sentence and its existing partial
remainder. The pinned provider's applicable integration gates come from
[ADR-0008](adr/0008-bounded-littlefs-growth.md#evidence-required-by-s22s23).
Permanent tests/fixtures are retained source inputs; the execution record below
identifies which ran on this close-out slice. Historical runs referenced by C1
retain their own source/profile identity. No existing small-capacity proof is
counted as a large-capacity result.

| Criterion | Retained evidence or exact remaining work |
| --- | --- |
| [ ] Larger files: at least 1 MiB | Host tests cover the mounted v4 format, full-size remount, overwrite, reclaim, interruption and corruption. Full-size guest verification remains open. |
| [ ] Larger directories: 1024 namespace entries | `growth_provider::tests::host_namespace_1024_entries_and_exact_255_byte_path_traverse_and_reclaim` exercises host traversal/churn/remount. `vfs::MAX_NODES` remains 32; [Aggregate accounting](#global-growth-quotas-and-mount-recount-october-26) now denies entry 1025 and recounts all non-root files/directories on host-backed remount. Guest enumeration remains absent. |
| [ ] Complete paths of 255 bytes | Optional provider `Path` checks exact 255-byte paths, rejects 256 bytes and depth 33 without truncation; host tests persist/reopen a nested 255-byte path. `USER_PATH_MAX` and VFS remain 64; ABI/navigation/file-handle and independent-checker widening remain absent. |
| [x] Bounded byte streams | `stream::tests` admission/rollback, short I/O, wrapped bytes, transfers larger than the queue, EOF/backpressure, cancellation and owner cleanup; Ring 3 `stream_probe.rs`/`.S` and exact `USER_STREAMS_READY` gate. See [C1 checklist](STREAMS.md#acceptance-checklist-and-retained-evidence). These are transport streams; they do not supply large persistent files. |
| [x] Explicit current file/namespace/handle quotas with exhaustion and cleanup | Constants and compile-time snapshot bounds; `vfs::tests::{short_writes_exhaust_and_reclaim_file_quota,namespace_quota_denial_preserves_files_and_remove_reclaims_slot}`; `file_quota_probe.rs` fifth-open denial before creation and close/truncate/remove reuse. V3 limits are 8192 bytes/file, 32 nodes, 64-byte paths, four file handles/process and twenty registry entries/process. |
| [x] Global data/namespace quotas in the optional growth core | [Quota slice](#global-growth-quotas-and-mount-recount-october-26): 1024 non-root entries and 32 MiB logical data, bounded read-only mount recount, exhaustion without quarantine, short extension prefixes, acknowledged truncate/remove reclamation and fault/cleanup tests. This is not guest ABI or durable per-owner accounting. |
| [ ] Per-owner data/namespace budgets for the growth profile | Global growth limits and process handle limits now exist. Persistent bytes have no durable owner accounting/reservation or quota-reporting ABI. Define owner lifetime and admission/reclamation across create, overwrite, remove, failed commit and process exit; implement and test before advertising these budgets. |
| [x] Partial file I/O with exact progress, failure and EOF semantics | `vfs::tests::every_file_cursor_preserves_binary_prefix_and_reports_quota_progress` checks all 8193 offsets and six request lengths (49158 cases), binary bytes, zero progress and remove/reuse. `storage_under_test::commit_tests::quota_short_write_acknowledgement_and_recovery_are_complete_snapshots` checks successful prefixes and 176 before/after I/O faults; `file_quota_probe.rs` targets Ring 3 writes crossing the inline limit, live independent cursors, repeated EOF and stale denial. |
| [x] Empty file I/O checks authority without consuming resources | `syscall::tests::empty_file_io_ignores_addresses_but_preserves_shape_and_handle_admission` covers null/extreme addresses and malformed shapes. Production-manager `run_empty_file_io_probe` uses every file slot at file capacity with null/extreme addresses and checks unchanged cursor/size, no pending request or consumed ID and exact slot cleanup. The validation-only Ring 3 file matrix in `stream_probe.rs`/`.S` checks all four file slots, read/write-only, directory/console/foreign/zero/stale handles and null/extreme addresses (54 calls), then normal exit and exact frame/active-process reclamation. The full validation and memory gates require `USER_FILE_EMPTY_IO_OK authority=true requests=0 reclaimed=true`; the parser rejects incomplete or nonzero-request proofs. |
| [x] Checked sector-callback prerequisite, unmounted | `storage_device::tests` covers partition/arithmetic/alignment bounds, command accounting/exhaustion, read-only admission, before/after read/write/flush errors, sticky quarantine and no-I/O cancellation/unwind disposal. `storage_under_test::commit_tests::growth_callbacks_share_the_production_device_fault_seam_without_touching_gfs2` adds 44 failures and legacy remount checks through the shared production device interface. See [scoped evidence](#checked-growth-sector-callbacks-october-20). This is not a mounted provider or a capacity result. |
| [x] Pinned provider core, optional host/freestanding slice only | [Core evidence](#pinned-growth-provider-core-october-20): pinned littlefs, `LFS_NO_MALLOC`, stable static caches, checked callbacks, exact process-incarnation file-slot admission, cross-mount stale denial, command exhaustion and no-I/O disposal. Host capacity/fault tests and C address/undefined sanitizer checks run in `cargo xtask test`. This row does not imply the mounted-runtime criterion below. |
| [ ] Selected growth-provider integration with bounded storage work | The pinned optional library now exists. Connect it to independently identified candidate media and real runtime/capability operations; retain complete wrapper/cache/stack budgets and actual process exit/fault/kill cleanup. Normal kernels still mount GFS2 and do not enable `growth-provider`. |
| [ ] Recovery and independent inspection for the larger provider | Optional host core adds 92 before/after sector errors with old/new readback, full-volume failure and remount. It uses the same C decoder for recovery; this is not an independent corruption oracle. Torn/reordered/lost-sector and second-recovery schedules, upstream interruption suite, raw corpus and independent decoder remain absent. S2.3 separately owns migration/activation/export/downgrade acceptance. |
| [ ] Validate resource/performance budgets before freezing C5 | The aggregate-quota core measures 13,912 bytes C state and 37,432 bytes reserved Storage plus Rust provider/handle state, checks depth 32 and command exhaustion. Logical aggregate quotas now exist; physical replacement reservations, real peak RAM/stack high-water and guest latency remain unmeasured. Run the ADR workloads on fresh/50%/90%-occupied volumes, including adverse random overwrite, and retain commands/flushes/amplification. No C5 growth budget is frozen. |

The remaining rows require implementation and local VM/host qualification. No
physical machine, independent human reviewer or multi-day run is required to
execute this scoped S2.2 work, so it is **Partial**, not **Blocked** on an external
dependency. The legacy snapshot implementation cannot be enlarged by changing
constants: its payload arrays, rollback copies, path representations and two
20 KiB slots are incompatible with the candidate capacities. The October 19 slice
adds no dependency, unsafe block, capacity increase, media-format or ABI version change.
Rollback selects the previous kernel/runtime/application bundle; empty handle
calls then return the prior argument error. No disk migration is needed.

### October 19 S2.2 close-out execution record

The tested implementation is clean commit
`9a673b5e808a01e0bf7ce62ed43fe9f3ee37461f`, based on
`40a46f4198e2d4c787e77b418dd936c4f2524b18`. The later evidence-only commit changes
no executable source. These are local reference-VM results with Rust 1.97.0,
QEMU 11.1.2 and the pinned firmware; protection tests use their four explicit
CPU-feature profiles. There is no remote or physical-device qualification.

| Command | Result and retained local evidence |
| --- | --- |
| Host portion of `cargo xtask test` | Passed: 24 ABI, 491 kernel, 37 shell and 73 xtask tests (625 total). Aggregate output is `build/s22-closeout-evidence/full-test-9a673b5-final.log`. |
| Full validation boot | Passed with the exact empty-file-I/O and C1 stream proofs plus fresh serial challenge: `build/validation-evidence/1792419910851168000/serial/`. Fresh-volume quota/write/readback boots passed too. |
| `cargo xtask test-serial` | Passed unchanged: `build/validation-evidence/1792419812909000000/serial-input/`, ready at 26,344 ms and complete at 27,868 ms. The earlier failed narrow run is retained separately. |
| `cargo xtask test-memory` | Passed, including empty I/O, streams, physical allocation rollback and cleanup: `build/validation-evidence/1792420380387639000/serial-memory/`. |
| `cargo xtask test-protections` | Passed: 16 harness regressions and all 52 exact-address CPU probes across four feature profiles. Output is `build/s22-closeout-evidence/test-protections.log`; individual manifests/logs remain under `build/exception-evidence/`. |
| `cargo xtask test-sdk` | Passed: `build/validation-evidence/1792420343960207000/serial-sdk/`. |
| `cargo xtask test-release` and `cargo xtask test-recovery` | Passed normal debug, release and read-only recovery: `build/normal-evidence/1792420958364812000/normal-debug/`, `1792421039519222000/release/` and `1792421100677094000/recovery/`. |
| `cargo xtask test-session-recovery` | Passed both actual CPU-fault and replacement-allocation failure fixtures, plus ten harness regressions: `build/session-recovery-evidence/1792421187067291000/`. |
| `cargo xtask test-network` final unchanged run | Passed both cases: `build/validation-evidence/1792421606198488000/network/` and `1792421639579697000/network-without-http/`. Prior failures remain retained below. |
| `python3 tools/test_storage_faults.py` | Passed independent decoding of 2,101 raw images: the prior 606-image corpus, 1,300 file-tool cases and 195 seeded-recovery images. Manifest, raw inputs and decoder logs are at `build/storage-fault-evidence/1792421394897790000/`. This reruns existing GFS2 coverage and does not qualify a larger provider. |
| Formatting, strict validation kernel-binary Clippy, Markdown links and kernel dependencies | Passed; command output and exact arguments are retained in `build/s22-closeout-evidence/` and `final-targeted-results.json`. |
| Complete `cargo xtask test` | **Failed** at existing wall-clock deadlines. No complete aggregate pass is claimed for this slice. |

Three complete-suite attempts on the unchanged implementation passed the host
portion but stopped at serial liveness bounds: two at the 30,000 ms serial-input
deadline, and one at the 60,000 ms full-validation deadline after late readiness
at 49,755 ms. The untouched starting commit's full-suite control also stopped at
the same 30,000 ms serial-input deadline, during progressing generation-stress
work: `build/validation-evidence/1792420196566522000/serial-input/` and
`build/s22-closeout-evidence/baseline-40a46f4-full.log`. Both standalone baseline
serial controls passed (27,296 and 29,032 ms), as did the unchanged implementation
control above. The sampled host load averages reached 20.77/17.46/15.34; these
observations support host timing variability, not a controlled performance result.
The commits are retained under the task's environmental-failure exception. Full
aggregate qualification remains unpassed; no deadline, iteration count or proof
requirement was relaxed.

The first network attempt passed its positive fixture, but the no-server boot
received a 65-byte TCP response and failed its strict negative proof. This is
consistent with the previously documented shared-port interference, without a
retained listener witness establishing its origin. A retry reached the guest
listener after the host fixture's unchanged 45-second trigger wait expired,
returning `sending on a closed channel`. The untouched baseline network control
and the final unchanged implementation run both passed. All failed logs/manifests
remain indexed; network transport and fixture port/timing/negative-proof policies
are unchanged.

Initial implementation commit `a5d531f` failed the shell's existing eight-page
linker assertion. Follow-up `9a673b5` moves the new authority matrix into the
existing validation-only ELF fixture, preserving the original shell assertions
and page limits. The failed aggregate log is retained as
`build/s22-closeout-evidence/genos-s22-full-a5d531f.log`.

`build/s22-closeout-evidence/evidence-index.json` indexes 99 manifests (including
aggregate/profile manifests and baseline controls, not 99 independent cases) and
hashes the command logs/results. Its SHA-256 is
`1b817a3eb3a4c3b517236479e25d7f5e0808dc5051236057ad1aa4eca2ec3df8`.
The implementation has 86 passing and six failed indexed manifests; baseline
controls have six passing and one failed manifest. Missing large-file,
namespace/path-capacity, owner-budget and measurement criteria above remain
unchecked. Neither the passing bounded proofs nor the environmental exception
closes S2.2.

### Checked growth sector callbacks (October 20)

**Partial: an unmounted prerequisite, not S2.2 closure.**
[`kernel/src/storage_device.rs`](../kernel/src/storage_device.rs) implements the
sector adapter specified by ADR-0008 without vendoring a filesystem or changing
the legacy mount. The existing ATA device, GFS2 cache and fault models now share
its `SectorIo` interface; their I/O ordering and error values are preserved.
The candidate adapter itself is not routed into the runtime or mounted by a
guest. Its tests exercise the real adapter code on host device models.

Construction accepts a nonempty, whole-4-KiB-block region whose last 512-byte
sector fits the 32-bit LBA interface. Partition discovery and device capacity
validation remain the caller's responsibility. Each callback checks the block,
512-byte alignment, nonzero length and complete range before issuing commands.
Erase explicitly writes eight all-ones sectors; the provider must prove the
block is free. Program passes checked sectors directly to the device, and sync
issues its flush. The adapter has no writeback cache to drain. The eventual C
wrapper must supply its static caches and publication/sync policy.

An exclusively borrowed operation guard spans one complete synchronous provider
operation. Its caller chooses a command limit no greater than 131,072, including
read, write and flush attempts that fail. Each callback reserves its full command
count before any I/O, preventing a budget shortage halfway through that callback.
The counter resets only for a new operation, never for an individual callback.
Device errors and budget exhaustion immediately quarantine the adapter; no later
callback or operation can issue I/O. Invalid requests and read-only mutation
denials consume no commands. A read-only sync is also a no-I/O success.

Cleanup never retries, flushes, formats or acknowledges a save. Dropping a guard
after unsynced writes quarantines its adapter, including host panic unwinding.
Dropping a clean/read-only guard permits later operations. A successful sync
clears the dirty flag; a later program re-arms it. Erroring reads stage each
sector so a failing device cannot publish that sector's partial bytes; earlier
successful sectors may already be copied and the caller must discard the entire
failed output. A failed final flush can already have changed stable media.
The adapter makes no filesystem atomicity or physical power-loss claim.

| Implemented prerequisite | Permanent regression and local evidence |
| --- | --- |
| Exact sector translation and durable successful sync | `callbacks_translate_exact_partition_sectors_and_sync_durable_bytes`; checks erased bytes, binary program/read equality and untouched sectors outside the region. |
| Invalid geometry, overflow, alignment and lengths | `invalid_geometry_alignment_lengths_and_overflow_issue_no_commands` and `last_representable_lba_is_allowed_without_wrapping`; exact last-LBA acceptance and no-I/O denial. |
| Fault quarantine and failed-read publication | `each_before_after_callback_command_failure_quarantines_without_cleanup_io` covers 26 before/after errors; `failed_read_never_publishes_the_failing_sector` covers four read faults. The production-seam test above covers another 44 before/after write/flush failures across writeback/writethrough, then remounts the untouched GFS2 region with the production decoder. |
| Exhaustion and operation lifetime | `budget_exhaustion_admits_whole_callbacks_and_never_wraps_or_resets_quarantine` and `exact_adr_ceiling_and_fresh_operation_budgets_count_every_attempt`; include exact 131,072-command operations and no-progress callback refusal. |
| Read-only, cancellation and cleanup | `read_only_operations_and_canceled_clean_admission_never_write_or_flush`, `cancellation_after_program_or_erase_never_flushes_and_seals_future_operations`, `synced_guard_can_be_reused_but_a_later_unsynced_write_rearms_quarantine`, `unwinding_disposes_a_dirty_guard_without_retry_or_flush`. |
| Bounded adapter metadata | `adapter_and_operation_metadata_stay_bounded_without_embedded_payloads` checks at most 32 bytes each on the tested host. One read scratch sector is 512 bytes. These are source/size bounds, not measured guest peak RAM/stack or the complete provider's 64 KiB budget. |

The retained command results are indexed in
[`S22_SECTOR_CALLBACK_EVIDENCE.json`](S22_SECTOR_CALLBACK_EVIDENCE.json).
The complete acceptance checklist above remains open for 1 MiB files, 1024
entries, 255-byte paths, per-owner data/namespace accounting, actual provider
integration, independent growth-format recovery and reference-VM workload
measurements. No external dependency blocks that implementation. This slice
adds no dependency or unsafe construct. Rollback reverts the adapter and shared
trait extraction together; the ABI and media format need no migration.

#### Local execution record

`cargo xtask test` passed end to end on clean implementation commit
`2cc83aba43ba39542c42a8a36a1ecf098d666128`, with clean source before and after,
on October 20 (1323.589 seconds). The host portion passed 724 Rust tests: 28 ABI,
556 kernel, 56 shell and 84 xtask tests. The suite also passed the complete
storage/network/serial matrix, standalone SDK, allocation rollback, all 52
exact-address protection probes across four profiles, normal debug/release and
read-only recovery, recovery transfer, session recovery, scripting, pipelines,
guest power and console workflows. No test, timeout, budget or requirement was
weakened. This is local reference-VM evidence with Rust 1.97.0, QEMU 11.1.2 and
the recorded firmware/profile, not remote or physical-device qualification.

The [evidence index](S22_SECTOR_CALLBACK_EVIDENCE.json) retains command results,
source hashes, the complete [suite output](evidence/s22-sector-callbacks/full-test.txt),
[validation serial](evidence/s22-sector-callbacks/validation-serial.txt), and
[105 passed manifests](evidence/s22-sector-callbacks/manifests.json) including
aggregate and individual probe/profile records, not 105 independent workflows.
The manifest bundle preserves original text and hashes; underlying device images
and other raw serial logs are not bundled. Targeted adapter/storage tests,
strict library/validation-binary Clippy, formatting, Markdown links and dependency
checks also passed. Changed-source unsafe inventory records were refreshed after
review with identical unsafe construct digests; inherited drift in five unrelated
sources remains outside this item. The evidence-only follow-up changes no
executable source. Generated Cargo and image output is removed after retention.

### Pinned growth-provider core (October 20)

**Partial: optional library and host-backed capacity proofs, not a runtime mount.**
The implementation is `kernel/src/growth_provider.rs` and `kernel/growth/`.
`growth-provider` compiles pinned littlefs v2.11.3, commit
`6cb4e86540eca0d9ba62500a298385c9d863c8be`; the unmodified sources, BSD-3-Clause
license and SHA-256 identities are retained in
[`PROVENANCE.md`](../kernel/growth/PROVENANCE.md). There are no build-time
downloads or new Cargo dependencies. Installed `clang` and `ar` are required for
this optional feature and its added full-suite checks; executable paths can be
set with `GENOS_GROWTH_CC` and `GENOS_GROWTH_AR`.

One exclusively borrowed, pinned `Storage` owns all C configuration/file/cache
addresses. Its opaque bytes live in `UnsafeCell`; mounted calls use a shared-cell
pointer, preserving C's retained aliases without fresh mutable backing references.
C uses `LFS_NO_MALLOC`, sixteen 512-byte file caches, 512-byte read
and program caches and a 128-byte lookahead. The wrapper reserves 32 KiB for C;
the measured host C object uses 11,736 bytes, and reserved storage plus Rust
provider/handle state is 37,416 bytes. Buffers borrowed for each call are separate.
The 64 MiB candidate geometry, 1 MiB per-file, 255-byte complete path, depth 32,
4 KiB I/O and 131,072-command operation caps are checked. Enumeration accepts
cursors through 1024. At this historical slice aggregate byte/entry quotas were
absent; the later [aggregate-quota slice](#global-growth-quotas-and-mount-recount-october-26)
adds mount recount and denial of entry 1025.

Sixteen global file slots and four per exact process incarnation are admitted
before create. Only one open per path is supported by this slice. Boot-lifetime
atomic identities never wrap or repeat across providers, storage-address reuse,
close or remount. Each read/write rechecks ownership, rights and generation.
Files survive owner cleanup; that hook releases only handle/cache slots, not
persistent allocations. It is not yet connected to actual process teardown.
Each successful nonempty write syncs the acknowledged prefix. Empty I/O validates
authority and performs no callback. Holes are rejected. Failed admitted mutations
quarantine the mount even if no sector write occurred, because C caches may have
changed. This conservative policy includes failed writable opens. A fresh mount
is required for recovery; no blind retry or automatic format occurs.

The C callback context borrows one checked `BlockOperation` for the complete
operation, including preflight metadata and file sync, then is explicitly cleared
before that guard dies. No C call yields or re-enters the coordinator. Disposal
sets pinned upstream `LFS_F_ERRED` before close, selecting the reviewed no-sync
branch; static-cache removal, repeated owner cleanup, normal drop and host unwind
issue no I/O. An interrupted synchronous admitted operation can still have an
unacknowledged on-media result. This wrapper does not promise whole-volume or
multi-file transactions. Callers discard failed read buffers.

`tools/test_growth_provider.py` verifies all five pinned inputs, runs the C
boundary under address/undefined sanitizers and compiles freestanding x86_64
objects with strict diagnostics and general-register-only soft-float flags. Its
assembly check rejects SIMD/x87 register use. The ELF symbol check rejects
unresolved dependencies, including hosted libc. Compiler static-frame reports are retained measurements of individual
functions, not call-chain high-water. `cargo xtask test` now runs this check and
the ten optional Rust host tests. The latter cover exact 1 MiB data after a host
device-model power cut, 1024-entry traversal/reuse, nested 255-byte path remount,
quota/identifier/command exhaustion, stale/foreign authority, read-only/corrupt
mount refusal, ENOSPC recovery and 92 before/after sector-command errors. Each
error schedule checks quarantine, no cleanup I/O, complete old/new file bytes and
an unchanged peer. Recovery uses the same decoder, so independent corruption
checking remains open. These model errors do not qualify physical power loss.

The [retained evidence index](S22_PROVIDER_CORE_EVIDENCE.json) identifies targeted
commands, source and output hashes. Normal GFS2 images and ABI remain unchanged, and rollback
removes the optional feature and these additive test commands. No data migration
is involved. The original S2.2 criteria remain unchecked where guest routing,
durable owner quotas (global quotas are added below), independent fault/corruption evidence and the ADR
occupancy/latency/stack workloads are still missing. These are local implementation
gaps, not a Linux/KVM or physical-hardware blocker.

The final implementation is clean `9f3966df42187e2b603034a29335de16b5c04412`.
Ten provider tests (including all 92 sector-error schedules), address/undefined
sanitizers, pinned-input checks, freestanding no-SIMD/no-unresolved-symbol checks,
strict host/target Clippy, formatting, links and dependency checks passed locally.
The final full run passed its initial 815 host Rust tests and C boundary checks,
then failed at `serial-persistence-create`'s unchanged 60,000 ms deadline before
issuing the fresh serial challenge. The untouched clean starting commit
`ae7d9328f7f72ba0eb4ec20841539edb312e711b` reproduced that exact phase/deadline
failure with the same tools/profile. Both guests were still progressing through
process-generation cleanup at the host stop. This supports the task's
environmental-failure exception; it does not establish a complete aggregate pass.
The source commits are retained, and no budget or probe is skipped or relaxed.

Two earlier attempts on `b8c334a` are retained too: one stopped at a host port
18080 bind conflict; the next passed networking/SDK/memory and 92 individual
CPU-profile probes before being deliberately interrupted for the aliasing fix.
After signal termination was denied by the host sandbox, applying that fix
caused the next fixture's required clean-source check to stop the attempt. The
follow-up moves C bytes into `UnsafeCell`, preserving retained C aliases across
calls, and passes the same ten host tests and strict Clippy. Neither incomplete
attempt is counted as a full pass or evidence of all 188 mapping probes.

The index retains all four aggregate outputs (three implementation attempts and
the untouched baseline), 136 manifests (133 passed, three failed, including
aggregate records), both failed serial transcripts and selected pre-fix validation
transcripts. Manifest paths/hashes record the original run layout; raw images and
other serial logs are not bundled. The full-source whitespace check also reports
unmodified upstream whitespace in the pinned licence/C/header inputs. Their
bytes are preserved to match the retained upstream hashes. Generated output is
removed after evidence retention. No complete final-source VM gate, remote CI,
independent review, physical-device or C5 qualification is claimed.


### Global growth quotas and mount recount (October 26)

**Partial: optional core only; guest GFS2 and ABI limits are unchanged.**
`Provider::mount` now selects 1024 non-root namespace entries and 32 MiB of
logical file payload. Directories and empty files each consume an entry; the
root consumes none. `mount_with_quotas` permits smaller explicit policies,
including zero data bytes, and rejects policies above those maxima before I/O.
These are logical limits, not physical-space reservations. A 32 MiB fully
occupied workload and replacement headroom remain part of the ADR workload gate.

Mount performs a read-only recount of the on-media namespace, under the same
131,072-sector-command budget as littlefs mount. C owns a fixed 33-directory
traversal stack and 256-byte path scratch inside pinned `Storage`; it does not
recurse or allocate. Recount checks entry/data/per-file/path/depth limits and
canonical ASCII names. Over-budget or malformed media are refused without
formatting, repair or counter normalization. All directory objects close on
every exit, including sector failure or exhausted command budget. Failed mounts
can dispose and reuse the pinned storage without a device callback.

`Usage` reports acknowledged logical bytes/entries to the trusted coordinator;
it is not a quota-reporting syscall. Failed or uncertain outcomes make usage
unavailable until a fresh mount reconstructs it. Namespace admission happens
before creation. Data admission shares the write's metadata/sync/flush command
budget: an overwrite spends only its extension beyond EOF and returns the
largest prefix fitting the remaining quota. Zero-progress quota denial does not
quarantine the mount, and overwrites remain possible at capacity. Empty I/O
still checks authority without callbacks. Counter increases and truncate/remove
reclamation occur only after the final successful flush. Closing a handle or
`release_owner` reclaims handles/caches, never the persistent bytes or entries.
Durable user identities and persisted owner attribution remain unimplemented;
`ProcessKey` is intentionally not treated as a durable filesystem owner.

Permanent regressions are in `kernel/src/growth_provider_tests.rs`:

- `host_namespace_1024_entries_and_exact_255_byte_path_traverse_and_reclaim`
  retains exact 1024-entry enumeration (now at root), denial of file/directory
  1025 before I/O, removal/reuse and nested 255-byte path readback after remount.
- `aggregate_quota_short_io_overwrites_reclamation_and_owner_exit` fills a
  reduced seven-byte global budget across two process incarnations, checks short
  writes/overwrites/EOF/zero progress, exit without persistent reclamation, and
  acknowledged truncate/remove/reuse. `quota_mount_recounts_or_refuses_without_mutating_media`
  checks lower-policy refusals, invalid policies and zero-byte policy.
- `quota_mutation_faults_recount_recovered_usage_and_dispose_without_io`
  injects every before/after sector-command error across create, mkdir, short
  extension, truncate and remove. It checks unavailable poisoned counters,
  callback-free cleanup and complete old/new recovered bytes/namespace counts,
  with an unchanged peer. Recovery and metadata checks use the same littlefs
  decoder, so they do not establish an independent corruption oracle.
- `every_mount_recount_read_fault_preserves_media_and_releases_scan_state`
  includes nested siblings and root files to check path backtracking, every
  before/after read failure, unchanged media and subsequent removal/reuse.
  `recount_command_exhaustion_shares_mount_budget_and_cleans_up_without_io`
  checks four budgets, including exhaustion within recount, with no extra
  cleanup I/O and successful read-only remount.

`kernel/growth/smoke.c`, run under address/undefined sanitizers, additionally
seeds a raw-shim namespace with 1025 entries, depth 33, a noncanonical name and
an externally created 256-byte complete path. Recount refuses each; removing
the offending node permits recount again. It also accepts depth 32 and a
255-byte path and preserves output counters on refusal. The raw shim is a
trusted C interface, not a capability; Rust performs canonical path admission.
The source pin and freestanding no-SIMD/no-unresolved-symbol checks still apply.

Measured host state is 13,912 bytes C, 32,768 bytes reserved `Storage` and 4,664
bytes Rust `Provider`: 37,432 bytes reserved total, below the unchanged 64 KiB
cap. Compiler per-function frame reports are not call-chain stack high-water.
No guest latency, occupied-volume, independent decoder or physical-power-loss
qualification is claimed. Runtime/media selection, Ring 3 large-file/path/entry
routing, durable owner budgets, broader interruption/corruption evidence and
reference-VM resource/performance qualification remain open. S2.3 separately
owns migration and activation. Rollback selects the previous optional library;
there is no format/ABI change or persisted counter to migrate. Older cores do
not enforce these added quotas.

The [retained quota evidence index](S22_GLOBAL_QUOTA_EVIDENCE.json) binds the
committed source, test commands, source/output hashes and the full-run record
below. This closes the optional global-quota row only; S2.2 remains Partial.

#### October 27 aggregate-quota execution record

The tested clean implementation is
`a173c4197feb106d754078956002c96d2ecf42fe`, based on
`79916aa5422193544fbc834fa4aff4cac2c85bcc`. The following evidence-only commit
changes no executable source. These are local ARM-host/x86_64 TCG results with
Rust 1.97.0, QEMU 11.1.2 and the pinned firmware/reference profiles. There is no
remote, physical-device or mounted-growth-provider qualification.

| Command or proof | Result and retained evidence |
| --- | --- |
| `cargo test --locked -p kernel --lib --features growth-provider growth_provider -- --nocapture` | Passed all 16 tests: 1 MiB file readback, 1024 entries and denial/reuse, exact 255-byte path, quotas, authority, physical ENOSPC and cleanup. [Output](evidence/s22-global-quotas/provider-tests.txt) retains 328 mutation, 274 mount-read and the existing 92 sector-error schedules, plus layout values. |
| `python3 tools/test_growth_provider.py` | Passed pinned-input checks, C address/undefined sanitizers, raw-shim quota/path/depth refusals and freestanding no-SIMD/no-unresolved-symbol checks. [Output](evidence/s22-global-quotas/c-boundary.txt) reports 40,772 bytes target C text and 408-byte maximum individual static frame; this is not measured call-chain high-water. |
| Strict host and x86_64-none library Clippy with `growth-provider` | Passed. [Host](evidence/s22-global-quotas/clippy-host.txt), [target](evidence/s22-global-quotas/clippy-target.txt). |
| Formatting, docs, kernel dependencies, unsafe inventory/review and whitespace | Passed; exact commands/results/hashes are in [targeted.json](evidence/s22-global-quotas/targeted.json). Four changed/new FFI constructs have refreshed semantic review records; only the growth source/caller and C boundary identities changed. |
| `CARGO_HOME=<temporary writable cache> ~/.genos-codex/fulltest` | **Passed the complete `cargo xtask test` gate** on the clean source above. [Full stdout](evidence/s22-global-quotas/full-test.txt), [run result](evidence/s22-global-quotas/full-run.json), all [277 passing manifest records](evidence/s22-global-quotas/manifests.json), and selected [validation](evidence/s22-global-quotas/validation-serial.txt)/[memory](evidence/s22-global-quotas/memory-serial.txt) transcripts are retained. Counts include aggregate/profile manifests, not 277 independent workloads. The protection matrix contributes 236 of those records. |

The first locked invocation stopped before tests because the sandbox denied a
missing crate archive write to the shared Cargo cache. Its [log](evidence/s22-global-quotas/cache-failure.txt)
and [result](evidence/s22-global-quotas/cache-failure.json) are retained. The
unchanged retry used a disposable writable Cargo cache populated from the locked
repository dependencies and read-only links to existing sources; missing small
crate archives were downloaded into that cache. It waited 7,132 seconds for the
machine-wide lock, then passed the host/C tests, storage/network/SDK/memory VM
phases, full protection matrix, normal/release/recovery boots, session recovery,
scripting, pipelines, console modes, power, console workflow and all five HVM
VirtIO cases. No test, deadline, iteration or resource budget was changed or
skipped. The full elapsed time includes the lock wait and is not performance
evidence for the storage provider.

Retained text records total about 1.1 MB. Regenerable images, binaries, other VM
serial transcripts and the temporary Cargo cache are removed after retention;
manifest contents preserve their original paths/hashes. The permanent source
tests reproduce the optional provider's deterministic fault schedules. This
record does not add an independent growth-format decoder or raw corruption
corpus, guest capacity routing, durable owner attribution, replacement
reservations or the ADR occupancy/latency/stack workloads. Those criteria remain
open in the checklist above.


## Offline littlefs import candidates (October 26)

**Partial: real offline conversion, without guest routing or activation.**
[ADR-0028](adr/0028-offline-littlefs-import-candidates.md) defines the bounded
interface and rollback policy. Stop all source/destination writers and use a
trusted exclusively owned directory:

```sh
cargo run -p xtask --features growth-import -- migrate-data SOURCE.img NEW_CANDIDATE.img
cargo run -p xtask --features growth-import -- verify-migrated-data SOURCE.img CANDIDATE.img
cargo run -p xtask --features growth-import -- downgrade-data SOURCE.img CANDIDATE.img NEW_V3.img
```

`downgrade-data` reads the actual candidate files through the read-only
provider. It requires the retained source for generation, insertion order
and identity. The complete tree and every payload must still match. A
separate read-only v3 image is published only when all entries fit v3.
Host tests cover binary extraction, changed inputs, a broken volume and
refusal after reading two 1 MiB files. Keep both original images.

The independently decoded GFS2 v3 or v4 source is unchanged. Conversion uses its
recovered snapshot and cannot infer which prior writes were acknowledged. All entries pass the
versioned source-manifest quotas/name policy before candidate writes. Import
preflight also reserves one of the provider's 1024 non-root entries for the
synthetic `/USER` directory, leaving at most 1023 source entries. Unsupported
kinds, directory payloads, case aliases, missing parents and incompatible parent
spelling are refused. Source limits still apply: 30 persistent entries, 1 MiB
files sharing 2 MiB and 64-byte paths. Wider manifest limits do not enlarge the source decoder.
No timestamps, modes or ownership are synthesized.

The 8 MiB image uses partition type `0x7d`, distinct from legacy `0x7e/0x7f`.
At LBA 64, a 4096-byte header region contains canonical `GENOS-MIGRATION 1`, source
`GFS2-3` or `GFS2-4` according to the selected record, target `littlefs-2.1`, `policy=ascii-ci-v1`, `metadata=absent`, `features=0`,
source SHA-256, embedded manifest length/SHA-256, fixed volume geometry and body
SHA-256 checksum. A 384 KiB region retains the exact ordered source manifest;
remaining aligned blocks hold the pinned littlefs volume. Header/manifest padding
is zero. Unknown envelope fields/versions, changed source identity, noncanonical
reserved bytes, malformed manifests and unexpected geometry fail before mount.
Checksums do not authenticate an untrusted image/operator.

The host constructs the candidate in memory through the real bounded provider,
using synced short-write loops. It then drops the provider and reopens through a
separate read-only adapter, enumerates the entire tree (including unexpected
entries), and compares exact paths, kinds, lengths and binary payloads. littlefs
iteration order differs from GFS2; the embedded manifest preserves source order,
while target comparison uses exact full paths. The provider is case-sensitive;
future guest routing must enforce the declared case-insensitive namespace policy.

Only after successful comparison does the existing private-file/sync/readback/
no-replace-link/directory-sync protocol publish the candidate. Readback validates
the complete namespace again and compares every image byte. Unix mode is `0600`.
No existing destination, alias or symlink is replaced. Ordinary errors clean up
owned temporary files; process loss may leave unselected `.genos-transfer-*`
orphans. A post-publication error reports uncertain acknowledgement. In-memory
provider flushes alone do not establish host artifact durability. Conversion
errors and pre-publication interruptions preserve the source and leave no candidate
authority; publication can leave only an absent or complete destination. Existing
selection records are untouched, and neither VM launcher mounts this candidate.

`storage_import_tests.rs` and `tools/test_storage_import.py` retain real-provider
roundtrip, binary/empty/nested data, source identity and manifest corruption,
unsupported policy/quotas, device errors before/after each conversion command,
full-volume refusal, 344 read-only recovery fault schedules each repeated twice,
target namespace mismatch, eight ordinary publication
failures and sixteen actual child-process cuts (including repeat interruption),
retry, source preservation and cleanup tests. The full test gate explicitly
enables `growth-import`; normal kernels and ordinary xtask builds retain their
features. Target reopen uses the same C decoder and is not an independent
corruption oracle. Independent target decoding/manifests, richer metadata,
guest runtime routing/activation, recovery-write fault qualification, downgrade
of modified volumes, a broader migrated-media corpus and physical cuts remain open.


### October 26 importer execution record

The retained [targeted output](evidence/s23-import/targeted.txt),
[xtask regression output](evidence/s23-import/xtask.txt),
[CLI results](evidence/s23-import/cli.txt) and
[strict host Clippy result](evidence/s23-import/clippy.txt) record the bounded
importer and legacy-manifest regressions. The feature uses the existing pinned
`sha2` dependency for both source/manifest hashes; it does not launch a Python
hasher for every namespace entry. No new registry dependency or toolchain was
introduced. The shared Cargo cache was read-only in this worktree sandbox; a
temporary writable cache supplied existing-lockfile crates without changing the
lockfile's registry versions.

The required locked `~/.genos-codex/fulltest` run of `cargo xtask test` passed
on clean implementation commit `51343e2d826930073783600844d527d2cbbdf774`,
ending at `2026-10-26T22:23:15Z`. The [result metadata](evidence/s23-import/full-result.json),
[complete output](evidence/s23-import/full.txt) and
[261 retained manifest records](evidence/s23-import/full-manifests.json) identify
the run. Total elapsed time includes a reported 3620-second machine-lock wait;
execution after lock acquisition was approximately 3522 seconds. This is a test
execution record, not a performance benchmark. No deadline, test or budget was
weakened or skipped.

The run passed 742 kernel tests, 11 optional provider tests, 136 xtask tests,
8 importer tests, both importer/manifest CLI harnesses, the legacy selected-image
boot, all 188 mapping-access cases, recovery transfer/session checks, scripting,
pipelines, console modes, shutdown/reboot, console workflow and the final HVM
matrix. Targeted output additionally records 292 conversion device-error
schedules and 344 read-only recovery schedules repeated twice. Retained manifest
paths refer to regenerable execution artifacts; raw images, logs and Cargo/build
output were removed after retention. The following evidence-only commit changes
no tested source. S2.3 remains **Partial** with the open criteria above.
