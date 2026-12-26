# December console candidate profile

**Experimental, developer-built, offline.** This is the proposed acceptance
scope for C5 and the first Stage 10 console review. No stable build, supported
predecessor, signed image, independent reproduction or candidate hash exists
in this package. Earlier [workflow](CONSOLE_WORKFLOW.md) and
[timing](PERFORMANCE.md) records apply only to their named sources.

## What to run

Use a clean checkout with the [reference tools and firmware](REFERENCE_VM.md).
Record the host, tool installation sources and versions, build flags and complete
output. Start with an empty build directory in a fresh working copy. Preserve
any existing data disk separately. The loader boots the matched kernel and
GRD1 initrd from the snapshot-backed image. The separate raw data disk persists.

```sh
git rev-parse HEAD
git status --porcelain
rustc -Vv
qemu-system-x86_64 --version
python3 tools/check_release.py
cargo xtask build-release
shasum -a 256 Cargo.lock tools/reference-vm.conf "$GENOS_OVMF_CODE" build/genos.img
cargo xtask test-console-workflow
```

Set `GENOS_OVMF_CODE` to the pinned firmware first. The workflow rebuilds
and drives the normal release shell on disposable media with **no NIC**
(`-net none`), one BSP, serial stdio, no display and a host QMP supervisor.
Retain its actual image hash, commands, manifests, UART and QMP streams and
disk hashes. Compare the image used with the recorded build. Investigate
differences before attributing results to an artifact. Do not ship the last
image left by an interrupted validation run.

**Interactive exception.** `make run`, `cargo xtask run` and `run-selected`
attach a modern VirtIO NIC with QEMU user networking and use `-no-reboot`.
They can reach the network. Isolate the host for these developer sessions.
A guest reboot can end the emulator. Ordinary `run` uses
`build/genos-data.img` and can change it. Never use a real disk for probes.

## Contract and exclusions

Only the following configuration is in scope. Other configurations and
capabilities have no support commitment.

* **Storage.** Trusted emulated legacy ATA PIO, raw 8 MiB MBR disk, one
  GenOS extent (0x7f writable or 0x7e read-only), alternating GFS2 records.
  The 32 VFS nodes include system entries. Check `space` before saving.
  Persistent files share 2 MiB with a 1 MiB file ceiling. The separate
  session pool has 1,024 entries and 512 blocks of 4 KiB, up to 1 MiB per
  file. It survives shell replacement only within the boot. Check short
  counts on 128-byte transfers. No multi-command transaction, live recovery
  of uncertain writes, wear management, physical power-loss guarantee,
  mounted growth provider, VirtIO block or cross-volume rename.
* **Network.** No network dependency or service. IPv4 sockets, DNS, ping,
  DHCP, TCP listeners, IPv6 control and UDP experiments, port forwarding,
  remote login, public services and network updates are outside acceptance.
* **Console and applications.** Printable ASCII commands (80 bytes, 16
  words), case-insensitive 64-byte canonical paths with ASCII letters,
  digits, dot, underscore and hyphen in components. Binary file contents
  are distinct from sanitized text display. See [terminal](TERMINAL.md)
  for editing, scripts, bounded pipelines, child quotas and cancellation.
  No Unicode, locale, full terminal emulation, POSIX shell, fork, dynamic
  linker, arbitrary executable search or mutable-file execution. No promise
  of fair scheduling or eight simultaneously busy applications.
* **Security.** One trusted operator controls input, supervisor and recovery.
  Trust the build host, compiler and dependencies, hypervisor, firmware,
  devices, boot bundle and installed programs. Ring 3 isolation, typed
  handles, NX/WP, SMEP/SMAP and quotas limit specific mistakes. Developer
  processes still have ambient authority. No login, multiuser permissions,
  hostile guest-code or device containment guarantee, secret storage,
  encryption, authenticated media, secure/measured boot, rollback resistance,
  IOMMU, side-channel defense, trusted clock, assured random source, TLS,
  signed distribution, automatic updates or incident-response SLA.
  See [threat audit](SECURITY.md), [unsafe review](F4_UNSAFE_REVIEW.md)
  and [support policy](../SECURITY.md).
* **Platform.** No SMP, extended AVX state, physical hardware, alternative
  accelerators, hotplug, suspend/resume, graphical desktop, audio, Wi-Fi or
  general peripheral support. See [remaining risks](KNOWN_LIMITATIONS.md).

## Compatibility and recovery

Rebuild the loader, kernel, runtime and applications together. BootInfo 1,
user ABI 19, syscall convention 1 and image layout 2 have separate version
spaces. The [installed program loader](../kernel/src/stored_program.rs)
requires a 32-byte `GAPP0001` header with matching ABI and layout and no
unsupported feature bits before admitting the ELF. This check does not
authenticate its publisher. Check feature bits before optional calls.
No stable SDK or binary
compatibility across revisions. Preserve the previous matched bundle with
its original disk. Never mix loader and kernel revisions during rollback.

GFS2 v3 holds 8 KiB per file and 17 KiB total. On partitions of at least
8,273 sectors, growth beyond either limit promotes to v4 with external
checksummed pages. Shrinking does not undo promotion. Older readers can
miss data or select a stale slot. Use [offline conversion](STORAGE.md#offline-gfs2-conversion-and-recovery)
to a new read-only image. Downgrade refuses excess data. Keep the original.
Future releases must declare reader and writer compatibility, test interrupted
conversion and activation in both directions and provide an authorized fallback
before accepting a predecessor. The optional UEFI A/B handoff has host tests only
and is outside this profile.

1. Use `shutdown` when responsive. Stop all writers and exclude competing
   processes. After an uncertain save, expect quarantine. RAM can show the
   acknowledged state while remount selects a newer complete generation.
   Durability assumes honest flushes and no unrelated damage. Do not replay
   appends blindly. Preserve the raw disk even if inspection fails.
2. In a trusted directory on a filesystem supporting hard links and sync,
   choose unused names. Inspect the default disk, back up the recovered image
   and verify its namespace before preparing a read-only recovery copy.

```sh
cargo xtask inspect-data
cargo xtask backup-data build/genos-data.img saved.img
cargo xtask manifest-data saved.img saved.manifest
cargo xtask verify-data-manifest saved.img saved.manifest
cargo xtask restore-data saved.img recovered.img
cargo xtask select-data saved.img recovered.img recovery.selection
cargo xtask run-selected recovery.selection
```

3. Stop at the first error. With no valid slot, retain the damaged disk and
   use an earlier verified backup. Never initialize over it. Ignore temporary
   files after interruption. Check any published destination against the
   retained source before reuse. Selection binds both paths and hashes and
   compares recovered entries. Keep both files stationary. Inspect expected
   bytes with `hex` before resuming work. Selection leaves the default disk
   alone. Resume writable operation only on a separate verified writable copy
   in an isolated checkout with the matching bundle. Reverting to an older
   backup loses subsequent changes.
4. For a failed shell see [serial recovery](SERIAL_RECOVERY.md). Validate
   the complete capture before authorizing restore or repair. Neither raw
   backup nor serial transfer saves the live session pool. Checksums cannot
   authenticate an attacker-controlled image.

## Dependency provenance

The [generated TSV](RELEASE_DEPENDENCIES.tsv) lists every locked package,
including optional, build, dev, platform-specific and host-only tools.
Each row records name, version, origin, SHA-256 and lockfile membership.
Registry digests come from Cargo's archive checksums. Local digests cover
the named package manifest only. Pin the clean Git revision for local code,
SDK and installed program sources. Header hashes bind the workspace manifest,
all four lockfiles and optional [littlefs sources and license](../kernel/growth/PROVENANCE.md).
The provider requires separate C compiler and archiver provenance if enabled.

Run `python3 tools/check_release.py --check` before packaging. After reviewing
a dependency change, regenerate with `python3 tools/check_release.py --write-inventory`,
inspect the diff and rerun the check. New origins require explicit tool review.
Keep locked offline builds as a separate check. At the December baseline
`e15cda01`, the independent ownership model lockfile omits kernel dependencies
and fails locked resolution. Its entries describe that file only.

Use `cargo tree --locked --offline -p kernel --target x86_64-unknown-none`
to inspect the normal kernel graph. It uses the local ABI, ChaCha20 and
zeroization crates. The host update verifier uses a separate dependency graph.
Lockfile membership cannot establish final linkage, license compliance,
advisory status, trusted authorship or cache integrity. Record the origins of
Rust, target libraries, Python, mtools, QEMU and firmware separately.

## Review before promotion

Run the [protection, boot and recovery checks](RELEASE_AUDIT.md).
Require fresh R1, S1/S2 and C1–C4 results on this bundle, an independent
workflow and recovery replay, the storage fault matrix, 1,000 fresh boots,
10,000 lifecycle cycles and a single 72-hour mixed run. Freeze latency and
resource budgets first, including complete interrupt-masked spans. Retain
failed attempts, exact baselines and unexplained differences as blockers.
Publish the actual source, dependency inventory, firmware and image hashes
with results before designating a candidate.

## Source settings

`python3 tools/check_release.py` compares this table with the VM configuration,
C5 quota checks and Rust declarations. Review `--table` output after changes.
Source checks cannot verify runtime behavior or the exclusion policy.

<!-- release table -->
| Source | Setting | Value |
| --- | --- | --- |
| reference-vm.conf | `accel` | `tcg,thread=single` |
| reference-vm.conf | `boot_device` | `ide-hd,drive=genos-boot,bus=ide.0,unit=0,bootindex=1` |
| reference-vm.conf | `boot_drive` | `if=none,id=genos-boot,format=raw,snapshot=on` |
| reference-vm.conf | `boot_order` | `strict=on,menu=off` |
| reference-vm.conf | `cpu` | `qemu64-v1,smep=on,smap=on` |
| reference-vm.conf | `firmware_sha256` | `33090cc07675baa5190d9f1e84bf5176b33bcbfa9bacac522961150cdb6dbb2a` |
| reference-vm.conf | `machine` | `pc-q35-8.2` |
| reference-vm.conf | `memory` | `512M` |
| reference-vm.conf | `profile` | `genos-q35-tcg-v4` |
| reference-vm.conf | `qemu_version` | `QEMU emulator version 11.1.2` |
| reference-vm.conf | `rust_release` | `1.97.0` |
| reference-vm.conf | `smp` | `1,sockets=1,cores=1,threads=1` |
| reference-vm.conf | `storage_controller` | `piix3-ide,id=genos-storage` |
| reference-vm.conf | `storage_device` | `ide-hd,drive=genos-data,bus=genos-storage.0,unit=0` |
| kernel/src/userspace.rs | `MAX_ASYNC_PROCESSES` | `9` |
| crates/abi/src/lib.rs | `USER_PROCESS_HANDLE_CAPACITY` | `8` |
| kernel/src/userspace.rs | `HANDLE_TABLE_CAPACITY` | `32` |
| crates/abi/src/lib.rs | `USER_FILE_HANDLE_CAPACITY` | `4` |
| crates/abi/src/lib.rs | `USER_SOCKET_HANDLE_CAPACITY` | `4` |
| crates/abi/src/lib.rs | `USER_STREAM_HANDLE_CAPACITY` | `4` |
| crates/abi/src/lib.rs | `USER_STREAM_CAPACITY` | `8` |
| crates/abi/src/lib.rs | `USER_STREAM_BUFFER_CAPACITY` | `32` |
| crates/abi/src/lib.rs | `USER_HEAP_PAGE_CAPACITY` | `32` |
| kernel/src/frame_grant.rs | `USER_FRAME_LIMIT` | `64` |
| kernel/src/frame_grant.rs | `GRANT_CAPACITY` | `8192` |
| kernel/src/vfs.rs | `MAX_NODES` | `32` |
| kernel/src/vfs.rs | `LARGE_FILE_BYTES` | `1048576` |
| kernel/src/vfs.rs | `MAX_PATH_BYTES` | `64` |
| crates/abi/src/lib.rs | `BOOT_INFO_VERSION` | `1` |
| crates/abi/src/lib.rs | `USER_ABI_VERSION` | `19` |
| crates/abi/src/lib.rs | `USER_IMAGE_LAYOUT_VERSION` | `2` |
| crates/abi/src/lib.rs | `USER_SYSCALL_ABI_VERSION` | `1` |
| crates/abi/src/lib.rs | `USER_CONSOLE_TEXT_MAX` | `80` |
| crates/abi/src/lib.rs | `USER_PATH_MAX` | `64` |
| crates/abi/src/lib.rs | `USER_FILE_READ_MAX` | `128` |
| crates/abi/src/lib.rs | `USER_FILE_WRITE_MAX` | `128` |
| kernel/src/vfs.rs | `MAX_FILE_BYTES` | `8192` |
| kernel/src/vfs.rs | `MAX_USER_BYTES` | `17 * 1024` |
| kernel/src/vfs.rs | `LARGE_USER_BYTES` | `2 << 20` |
| kernel/src/session_volume.rs | `ENTRIES` | `1024` |
| kernel/src/session_volume.rs | `FILE_BYTES` | `1 << 20` |
| kernel/src/session_volume.rs | `BLOCKS` | `512` |
| kernel/src/session_volume.rs | `BLOCK` | `4096` |
| kernel/src/storage_format.rs | `RECORD_VERSION` | `3` |
| kernel/src/storage_format.rs | `LARGE_VERSION` | `4` |
| kernel/src/storage_format.rs | `SLOT_SECTORS` | `40` |
| kernel/src/storage_format.rs | `SECTOR_BYTES` | `512` |
| kernel/src/storage_format.rs | `DATA_PAGE` | `4096` |
| kernel/src/storage_format.rs | `PARTITION_TYPE_GENOS` | `0x7f` |
| kernel/src/storage_format.rs | `PARTITION_TYPE_GENOS_READ_ONLY` | `0x7e` |
| userspace/shell/src/parser.rs | `INPUT_CAPACITY` | `80` |
| userspace/shell/src/parser.rs | `WORD_CAPACITY` | `16` |
| tools/xtask/src/main.rs | `DATA_IMAGE_BYTES` | `8 * 1024 * 1024` |
<!-- release table -->
