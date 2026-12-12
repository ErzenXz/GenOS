# GenOS

**A small, understandable operating system built to become fast, focused, and pleasant to use.**

[![CI](https://github.com/ErzenXz/GenOS/actions/workflows/ci.yml/badge.svg)](https://github.com/ErzenXz/GenOS/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-c9a252.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-x86__64-565854.svg)](#build-and-run)
[![Stage](https://img.shields.io/badge/stage-experimental-d6a752.svg)](#project-status)

GenOS is a from-scratch `x86_64` operating system written in Rust. It boots through its own UEFI loader, enters a `no_std` kernel, creates Ring 3 processes with separate address spaces, mounts bounded persistent storage, configures a VirtIO IPv4 network, and opens a serial terminal backed by a userspace shell.

GenOS is **not a Linux distribution** and does not use the Linux kernel. QEMU supplies virtual hardware, not an operating-system runtime. The bootloader, kernel, process model, syscalls, shell, storage, and network stack in the image are GenOS code.

## Project status

See the [console release dashboard](ROADMAP.md#console-release-dashboard) for the ten milestones, current evidence and remaining release checks.

GenOS is an **experimental developer preview**. The active product path is serial-first and intentionally runs without a framebuffer UI.

The current system is useful for:

- learning and experimenting with UEFI, x86-64, Rust, paging, interrupts, processes, capabilities, storage, and networking;
- testing early operating-system contracts in a controlled virtual machine;
- contributing to an architecture while its compatibility commitments remain small.

It is not suitable for:

- important or irreplaceable data;
- secrets or hostile workloads;
- production services;
- daily-driver use;
- untested physical hardware;
- existing Linux or Windows applications;
- environments that require a maintained security or compatibility contract.

Read the [known limitations](docs/KNOWN_LIMITATIONS.md) before treating a demonstrated feature as a supported one.

## Why build another operating system?

Mainstream operating systems solve enormous compatibility and hardware problems. GenOS explores a different starting point:

- **Small before clever.** Every subsystem must justify its complexity.
- **One coherent product.** Kernel, userspace, applications, and tools evolve together.
- **Explicit authority.** A PID, path, port, or internal slot does not grant access by itself.
- **Transactional failure.** Partial construction and mutation must roll back cleanly.
- **Measured performance.** “Fast” and “lightweight” require reproducible numbers.
- **Understandable internals.** A contributor should be able to trace ownership from entry to cleanup.
- **Honest scope.** A narrow experiment is described as a narrow experiment.

The long-term goal is to build a system that can beat larger platforms on defined workloads while remaining inspectable and coherent. It is not credible to claim universal superiority over Linux, Windows, macOS, or BSD. GenOS will compete one published metric and one proven contract at a time.

## What works today

The GenOS 0.56 experimental baseline includes:

### Boot and architecture

- repo-owned `x86_64` UEFI bootloader;
- ELF kernel loading and a versioned boot-information contract;
- Rust `no_std` monolithic kernel;
- GDT, TSS, IDT, PIT/PIC interrupt setup, and serial diagnostics;
- gap-safe physical frame discovery across firmware memory-map holes;
- supervisor page-table cloning and isolated user address-space roots.

### Processes and authority

- separately linked `INIT.ELF` and `SHELL.ELF` Ring 3 applications;
- private code, data, guarded stack, saved context, and CR3 per process;
- timer-driven preemption and bounded round-robin scheduling;
- process-local page-fault containment for the currently handled user faults;
- ABI 18 through a DPL3 `int 0x80` gate with scalar and user-buffer validation;
- one authoritative typed handle table per process;
- generation-safe file, directory, endpoint, console, lifecycle, process, and socket capabilities;
- exact asynchronous request identity and stale-completion rejection;
- exit, fault, kill, cancellation, and reap cleanup paths;
- an isolated Ring 3 serial shell with file and job-control commands;
- a fail-closed emergency Ring 0 console limited to diagnostics and power control.

### Storage

- writable RAM-backed temporary filesystem;
- PCI-discovered ATA reference path;
- bounds-checked MBR partition access;
- fixed write-back cache;
- alternating bounded persistent filesystem generations for `/USER/`;
- image inspection, conservative repair, torn-generation fallback, corruption reporting, and read-only recovery.

### Networking

- modern VirtIO 1.x PCI negotiation and split RX/TX virtqueues;
- bounded DMA-visible buffers behind a frame-device boundary;
- Ethernet, ARP, IPv4, ICMP, UDP, DHCP, DNS, and TCP parsing and state;
- generation-safe UDP and TCP socket capabilities;
- scheduler-driven bounded UDP and TCP client transactions;
- exclusive TCP listener authority and bounded backlog;
- four global passive slots, two per process owner, bounded concurrent streams and readiness waits;
- deterministic host-side and QEMU network proofs.
- a [maintained TCP requirement/test inventory](docs/TCP_REQUIREMENTS.md) covering all 119 RFC 9293 identifiers and explicit timing/congestion gaps.

### GenOS 0.55 additions

- concurrent bounded TCP, sustained-loss/reordering tests, scheduler readiness, and MSI-X completion;
- gap-safe receive delivery, validated reset/ACK handling, and bounded zero/small-window sends;
- [IPv6 SLAAC, DAD, neighbor replies, and ICMPv6](docs/IPV6.md); IPv6 sockets remain open;
- [offline standalone SDK and real Ring 3 execution](docs/SDK.md);
- disposable test volumes and preservation of the user disk during build/test/clean;
- `make bench` and [recorded development benchmarks](docs/PERFORMANCE.md).

### Verification

- host unit tests for core bounded state and parser behavior;
- serial boot diagnostics;
- QEMU smoke tests through real Ring 3 and device paths;
- scheduler and CR3-switch measurements for their narrowly defined paths.

### Important qualification

GenOS now enables and verifies NX and CR0.WP, plus CPUID-supported SMEP/SMAP, after switching to supervisor-only kernel mappings. Text, read-only data, writable data and the IDT receive explicit page permissions. Real CPU fault probes verify user data/stack NX, IDT/text write protection, SMEP and SMAP. See [ADR 0003](docs/adr/0003-explicit-cpu-page-protections.md).

The allocator uses a bitmap for up to 8 GiB of usable memory across 64 ranges, with overlap/capacity refusal and lossless reclamation. Clone rollback is tested at every allocation in a host fixture; real process construction is tested at all ten allocation points. See [ADR 0004](docs/adr/0004-bitmap-frame-ownership-and-rollback.md).

The system remains single-core and experimental. The admitted VM now has guarded and measured kernel stacks, sealed inherited aliases, bounded owner grants and per-owner quotas. Its CPU context preserves private segment selectors and pending x87 state alongside legacy FP/SIMD registers, with fixed zero FS/GS bases and disabled debug/fast-entry policy. Complete CPU-profile and nested-fault qualification, device/DMA lifetime, coverage-guided fuzzing and sustained validation, scalable memory/storage, production networking, identity/TLS, packages, userspace graphics and physical hardware remain open.

## Immediate engineering priority

The next product is a dependable kernel and useful terminal on a pinned reference
VM. Graphics stays deferred. The [research-backed roadmap](ROADMAP.md) separates
implemented local slices, missing contracts and release evidence, with three targets:
verified kernel reference, useful console preview, then stable console reference.

The latest foundation work adds checked boot memory admission, private eager
x87/MMX/SSE process state, uncertain-commit write quarantine, transactional
snapshot mounting, physical alias sealing, user-copy and local TLB contracts,
and a [versioned VM candidate](docs/REFERENCE_VM.md). The [audited console
checklist](ROADMAP.md) keeps its original 100-item denominator and distinguishes
scoped local evidence from a stable release.
Next work: complete CPU context/nested-fault containment, sharing/DMA and raw
reference retirement, scalable storage, shared-state/module ownership, and
coverage and sustained tests. General application launch and bounded streams come
before pipelines; scalable recoverable storage comes before trusting editor saves.

Current work includes scoped proofs, not a stable release. CI workflow publication
is now authorized and [PR #9](https://github.com/ErzenXz/GenOS/pull/9) is integrated.
All eighty-three verification checks are required on `main` under
the [published policy](docs/CI_POLICY.md). An explicit hardware CPU variant now
passes the four strict exception/return probes that TCG could not deliver.
The logical timer now preserves fallback time when hardware interrupts start;
the coverage lane retains immutable source/input evidence and includes handle
operation sequences. These remain bounded foundation results.
See [current limitations](docs/KNOWN_LIMITATIONS.md), [verification](docs/VERIFICATION.md),
and the [September 2026 primary-source research](docs/research/README.md).

## Architecture

```text
UEFI firmware
    |
    v
GenOS bootloader
    |  loads kernel ELF + initrd + versioned boot data
    v
GenOS kernel
    |-- architecture      GDT / TSS / IDT / interrupts / privilege entry
    |-- memory            physical frames / page tables / user mappings
    |-- process           Ring 3 contexts / lifecycle / capabilities
    |-- runtime           scheduling / requests / VFS and network completion
    |-- storage           RAM VFS / persistent snapshots / block transport
    |-- networking        VirtIO queues / Ethernet / IPv4 / UDP / TCP
    |-- input             serial and current PS/2 fallback transport
    `-- diagnostics       serial markers / recovery console / measurements
          |
          v
    Ring 3 userspace
    |-- runtime library
    |-- INIT.ELF
    `-- SHELL.ELF
```

The kernel remains intentionally monolithic while contracts are established. “Monolithic” does not mean one source file or unrestricted mutation. The roadmap requires explicit subsystem ownership and narrow interfaces before SMP and broader feature work.

## Serial terminal

| Action | Control |
| --- | --- |
| Start GenOS | `make run` or `cargo xtask run` |
| Enter a command | Type over the QEMU serial console and press Enter |
| Edit input | Printable characters and Backspace |
| List commands | `help` |
| Show network state | `net` |

The Ring 3 shell supports commands including `help`, `echo`, `uname`, `net`, `clear`, `ls`, `cat`, `stat`, `touch`, `write`, `append`, `mkdir`, `rm`, `run init [hold]`, `ps`, `kill JOB`, and `wait JOB`.

A successful reference boot writes `SERVER_TERMINAL_READY`, `SERIAL_TERMINAL_READY`, and `GENOS_READY`, then presents the `genos>` prompt.

## Build and run

### Requirements

- Rust 1.97.0, pinned by `rust-toolchain.toml` (1.97 is the declared minimum supported version);
- `x86_64-unknown-uefi` and `x86_64-unknown-none` Rust targets;
- QEMU 8.2 or newer with EDK2/OVMF firmware for the versioned developer VM; exact QEMU 11.1.1 and the recorded firmware digest for reference qualification;
- Python 3.12 or newer for the source-archive CPU and boot validation harnesses;
- `mtools`.

On macOS with Homebrew:

```sh
brew install qemu mtools
rustup target add x86_64-unknown-uefi x86_64-unknown-none
```

On Ubuntu or Debian:

```sh
sudo apt-get install qemu-system-x86 ovmf mtools
rustup target add x86_64-unknown-uefi x86_64-unknown-none
```

### Commands

```sh
# Build build/genos.img
make build

# Boot the image in QEMU
make run

# Run workspace tests, rebuild, and execute the QEMU smoke suite
make test

# Run the current pull-request checks
cargo fmt --all -- --check
python3 tools/check_docs.py
cargo clippy -p genos_abi -- -D warnings
cargo clippy -p xtask -- -D warnings
cargo clippy -p bootloader --target x86_64-unknown-uefi -- -D warnings
cargo clippy -p kernel --lib -- -D warnings
cargo clippy -p kernel --bin kernel --target x86_64-unknown-none -- -D warnings
cargo clippy -p genos-user-runtime --target x86_64-unknown-none -- -D warnings
cargo clippy -p genos-init --profile userspace --target x86_64-unknown-none -- -D warnings
cargo clippy -p genos-shell --profile userspace --target x86_64-unknown-none -- -D warnings
cargo test --workspace
cargo check -p bootloader --release --target x86_64-unknown-uefi
cargo check -p kernel --release --target x86_64-unknown-none
cargo check -p genos-user-runtime --profile userspace --target x86_64-unknown-none
cargo check -p genos-init --profile userspace --target x86_64-unknown-none
cargo check -p genos-shell --profile userspace --target x86_64-unknown-none

# Remove generated artifacts
make clean
```

## Repository layout

```text
bootloader/       UEFI loader and kernel ELF loading
crates/abi/       Versioned bootloader-kernel and userspace contracts
kernel/           no_std kernel, architecture, runtime, storage, and network
userspace/        no_std runtime and independently linked applications
tools/xtask/      Image, initrd, QEMU, and smoke-test automation
docs/             Subsystem contracts, limitations, quality plan, and ADRs
.github/          CI, issue forms, and contribution workflow
```

## Documentation

- [Roadmap and acceptance gates](ROADMAP.md)
- [Engineering quality plan](docs/ENGINEERING_QUALITY.md)
- [Known limitations](docs/KNOWN_LIMITATIONS.md)
- [Userspace boundary and ABI](docs/USERSPACE.md)
- [Runtime ownership](docs/RUNTIME.md)
- [Storage format and recovery](docs/STORAGE.md)
- [Networking contracts](docs/NETWORKING.md)
- [Architecture decision records](docs/adr/README.md)
- [Contribution guide](CONTRIBUTING.md)
- [Security policy](SECURITY.md)

## Roadmap at a glance

- [x] Experimental UEFI/Ring 3/capability, memory hygiene, readable terminal, bounded storage/network and external SDK slices, with local evidence
- [ ] R1: complete foundation ownership, CPU context, failure handling and reproducible verification
- [ ] R2: general native applications/streams, useful storage, complete terminal and recovery workflows
- [ ] R3: stable console reference under a frozen profile, sustained qualification and independent reproduction
- [ ] Hardened/network profile: explicit authority, secure entropy/time/trust, reviewed TLS and trusted distribution
- [ ] Physical console profile: one qualified machine; modern devices and SMP/power as separately tested capabilities
- [ ] Userspace graphical product after the console and required application/security/device contracts

The current level remains Experimental. A console-only release does not need a
compositor, full POSIX compatibility, every hardware driver or a microkernel rewrite.
See [ROADMAP.md](ROADMAP.md) for task IDs, dependencies and measurable exit criteria.

## Performance and comparisons

GenOS tracks performance only where the experiment is reproducible. Initial metrics include:

- firmware entry to usable serial prompt;
- idle allocated frames, memory, wakeups, and CPU time;
- kernel, application, and disk-image size;
- syscall, process lifecycle, scheduler, and address-space-switch latency;
- storage commit, restore, and recovery;
- UDP and TCP latency, throughput, recovery, CPU cost, and queue occupancy;
- later, input-to-frame and compositor latency.

A comparison with Linux or another system must pin both configurations, use the same hardware or VM definition, publish the workload and raw samples, report variance and failures, and state missing features that affect the result. One benchmark result applies only to that experiment.

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md), the [roadmap](ROADMAP.md), the [quality plan](docs/ENGINEERING_QUALITY.md), and the [known limitations](docs/KNOWN_LIMITATIONS.md) before changing a kernel contract.

Good changes are focused, bootable, measurable, and explicit about authority, unsafe assumptions, failure, cleanup, compatibility, and rollback. Major scheduling, memory, interrupt, ABI, storage, networking, security, driver, or package decisions should begin with an architecture proposal and end with an architecture decision record.

Report security concerns through the private process in [SECURITY.md](SECURITY.md).

## License

GenOS is released under the [MIT License](LICENSE).

## The ambition

GenOS can become lighter, easier to inspect, and more coherent than larger systems for selected workloads. Reaching that point requires stronger fundamentals, not louder claims. The project will publish what it proves, record what it does not, and improve one reviewable change at a time.
Export an application with `cargo xtask new-app PATH`, verify it with `make test-sdk`, and measure development boots with `make bench`.

Memory failure injection: `cargo xtask test-memory`. CPU-fault matrix: [exception harness](tools/test_exception_entry.py). Latest integration evidence: [verification](docs/VERIFICATION.md).


Normal startup now omits the development proof suites. `make build` creates a
normal development image; `make run` builds and boots the optimized normal image.
Use `make build-test` for explicit validation startup and `make test-release` for
interactive checks of both normal images. See [boot modes](docs/BOOT_MODES.md),
[single-core admission](docs/SINGLE_CORE.md), and the
[parser stress harness](tools/parser-stress/README.md). These advance the
foundation gates; GenOS remains experimental.


The normal terminal now keeps development event traces out of interactive output.
Use `mem` for allocator counters and consistency; each read-only `/MEMORY.STATUS`
handle keeps a coherent snapshot through partial reads.
The `clear` command clears the serial terminal, and ordinary application output is
shown without syscall trace prefixes. Validation images retain their detailed logs.
