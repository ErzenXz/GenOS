# Bounded file tools (C2)

The interactive Ring 3 shell now dispatches `cp SOURCE TARGET`,
`mv SOURCE TARGET`, `edit PATH LINE TEXT`, `addline PATH TEXT` and
`delline PATH LINE`. These are bounded file operations, with one-based lines,
printable ASCII/LF editing, 512-byte files and the existing 32-node namespace.
`mv` replaces an existing file; directory moves are unsupported. Copy can read
stored VFS file bytes admitted by the process directory scope; every destination and every
move source must be below `/USER`. `cat`, `stat`, `mem`, `net` and
`cat /STORAGE.STATUS` provide viewing and diagnostics.

Call 62, negotiated with optional ABI 19 feature `USER_FEATURE_FILE_TOOLS` (8),
copies and validates all arguments before parking the process. The coordinator
checks the exact owner incarnation, request ID, scope and command before any
mutation, resolves every original traversal component against the VFS, then
runs `file_tool_command::Command::apply` in the scoped snapshot/commit adapter.
One parked request per process and one executing coordinator command bound
staging; no heap allocation, temporary namespace node or extra handle is used.
Copy needs at most 17 32-byte reads including the EOF probe. Process death before
dispatch cancels publication; once admitted by the coordinator, the bounded
operation completes without scheduling another process. There is no mid-commit
cancel/undo guarantee. One-shot line editing reads the latest file and publishes
in the same dispatch, so it retains no stale editor session or conflict window.

Successful moves revoke all source/destination path capabilities across all
processes, including case-only aliases. Failed saves retain both capabilities.
Copy/edit preserve path capabilities and their offsets, like existing writes;
they observe replacement bytes on subsequent reads. Open handles have no inode
identity. See the [ABI decision](adr/0018-bounded-file-tools.md).

Copy reads stored VFS bytes, rather than opening a process file capability.
Consequently `cp /MEMORY.STATUS ...` copies the boot-seeded report; `mem` and
`cat /MEMORY.STATUS` request fresh per-open samples. Copy is unsuitable for
capturing current memory diagnostics. Unifying synthetic per-open sources with
handle-based copy remains open. The generic stream component is exercised over
real `StreamPool` queues, but this shell command accepts named VFS files only.

Viewing is sanitized bounded display. Existing `cat` rendering omits blank
records and wraps long records; it does not preserve exact text layout or raw
bytes. The line editor still counts actual LF-delimited file lines, including
empty lines. Blank-record display fidelity remains open.


The shell also dispatches `dns NAME [SERVER_IPV4 PORT]` over owned UDP and
`ping IPV4` over owned ICMP echo sockets. The [bounded protocol decision](adr/0020-bounded-console-network-diagnostics.md)
records the interface, budgets, source review, cancellation and compatibility.
ABI call 0 still returns a constant. Interactive guest execution evidence for
this close-out is pending; the item remains Partial until that gate passes.

## Acceptance checklist and retained evidence

This enumerates the whole roadmap sentence, including its conditional network
clause. The current implementation passed the [committed-source gate below](#current-implementation-verification).
Historical evidence is identified separately.

- [x] **Copy around real storage/stream interfaces:** `file_tools_tests` exercises
  real VFS reads and seven-byte `StreamPool` queues, partial reads, EOF,
  `WouldBlock`, cancellation, terminal failures and owner cleanup/reuse.
  `file_tool_command_tests` adds the production command adapter, cwd/root checks,
  file/node exhaustion and failed-publication preservation. Active Ring 3
  dispatch and read-back pass in both current normal debug/release transcripts.
- [x] **Atomic file move/rename:** real `RamVfs::rename_file` replaces without an
  extra node, including at full namespace capacity. Existing component tests
  cover node order, same-file/case aliases, invalid parents and non-files. The
  storage fault test covers old-or-new remount and acknowledged RAM rollback.
  New `file_tool_probe` checks exact requests, failed-completion handle retention,
  cross-process revocation, stale generations, kill/reuse and frame recovery;
  both guest markers are required and retained in the current validation run;
  normal transcripts also exercise move/replace, read-back and source removal.
- [x] **Text viewing:** `TextView` covers all 256 data bytes. Active `cat` reads
  owned file handles and console admission sanitizes data. Historical terminal
  interleaving evidence is in [TERMINAL.md](TERMINAL.md).
- [x] **Text editing:** component tests cover replace/delete/append, terminators,
  invalid text/lines, discard and overflow. The production adapter additionally
  rejects binary files and preserves the full namespace on failed edits.
  Current normal debug/release transcripts exercise every line operation,
  empty replacement, failed-line preservation and subsequent successful reuse.
- [x] **Diagnostics through real interfaces:** existing `stat`, `mem`, `net` and
  `/STORAGE.STATUS` report file metadata, per-open allocator samples, network
  configuration and explicit persistent quarantine/acknowledgement state.
  Current normal transcripts and the storage fault corpus retain these proofs.
- [ ] **Conditional DNS tool:** bounded arbitrary ASCII hostname/question/answer
  codec and owned UDP command implemented in `userspace/shell/src/dns.rs`.
  Nine codec/transport-seam tests pass, including malformed/truncated/foreign
  responses, hostname/packet exhaustion, open failure, timeout and all acquired
  handle cleanup paths. `tools/xtask/src/dns_fixture.rs` and `normal_boot.rs`
  require deterministic guest success, wrong transaction, timeout and reuse;
  execution evidence is pending.
- [ ] **Conditional ICMP ping:** socket protocol 3, exact owner/request routing
  and bounded real `NetworkStack` echo transport are implemented. Production
  packet/SocketSet tests cover forged/truncated/foreign packets, phase deadlines,
  transmit failure, cancellation, stale replies, socket/tag exhaustion and reuse.
  Scoped read-only source review found no blocker; this is not independent human
  review. Normal NIC/no-NIC `ping` execution evidence is pending.


## Copy and publication

`FileReader` borrows real VFS file bytes immutably through collection, so an
in-flight file copy cannot observe concurrent source mutation. `CopyJob::poll`
does one read of at most 32 bytes through a supplied bounded reader, including
`FileReader::read` or `StreamPool::read` with its exact owner's registry. It
retains short reads, retries `WouldBlock` and requires drained EOF before
`finish` returns an owned `FileBuffer`. A 512-byte input needs a final one-byte
EOF probe; a larger input fails with `NoSpace` rather than publishing a prefix.
An invalid returned count or a terminal read error retires the job and clears
staging. A completed or retired job performs no more reads.

Cancel clears staging and prevents publication. Dropping an unfinished job
discards its private buffer. Neither path creates a temporary VFS node, truncates
an existing destination or owns a handle. The caller retains ownership of stream
handles and readiness registrations and must close/cancel them on its normal
cleanup path. Stream input already consumed is not rewound. Each job contains a
fixed 512-byte buffer. The integrated file command serializes staging in the
coordinator; arbitrary process-visible streaming copy jobs are not exposed.

After releasing the immutable source borrow, `FileBuffer::write_to` replaces or
creates a whole bounded RAM file. Existing destination bytes survive validation
or namespace-quota errors. It must run inside the existing
[scoped VFS mutation/commit adapter](VFS_TRANSACTIONS.md). RAM success alone is
not a persistence acknowledgement. The component does not acquire path authority,
resolve working directories, check process rights or bypass a quarantined mount;
those checks belong to the runtime adapter before invoking it.

## Rename and editor save

`RamVfs::rename_file(source, target, replace)` admits canonical absolute VFS paths,
checks the source is a file, validates the target parent and checks replacement
policy before mutating any node. It does not copy then delete the payload or
allocate another namespace slot. It works at the 32-node limit. With `replace`
false a distinct existing file returns `Exists`; true replaces that file and
reclaims its node. A case-insensitive same-file alias changes only stored spelling.
Directory moves and cross-volume copy/delete fallback are unsupported.

The rename is one RAM operation inside one snapshot commit. Failed commits
restore both old names and contents before publishing the storage quarantine
diagnostic. An uncertain acknowledgement can recover the complete old namespace
or the complete renamed namespace after remount; the source payload is present
under its old or new name. Successful replacement intentionally removes the old
destination's payload. This does not promise both copies of that destination.
These are the existing GFS2 device/flush assumptions, not physical power-loss
qualification.

`TextEditor` stages printable ASCII and LF, rejects binary/control input, and
supports one-based replace/delete plus append-line operations. A final LF
terminates a line without adding a phantom empty line. Replacement preserves
that line's existing terminator; append adds a separator when needed and ends
the new line with LF. Invalid text, missing lines and quota errors preserve the
entire editing buffer. Discarding the editor leaves the VFS unchanged. Its
finished `FileBuffer` uses the same whole-file mutation/commit path as copy;
no truncate-then-write save is needed at this file bound. It does not detect
other writers between opening an editor and publication. The integrated
one-shot commands avoid this window by reading and publishing in the same
coordinator dispatch.

## Viewing and diagnostics

`TextView` reads bounded caller buffers, preserves LF and replaces every other
control/non-ASCII byte with `?`, matching the terminal display profile. It does
not emit terminal escape operations. `Usage::read` reports live RAM namespace
nodes, their limit, total file payload bytes and the per-file limit. These counts
are not disk free-space, storage health or a durability acknowledgement. The
existing `/STORAGE.STATUS` and [storage contract](STORAGE.md) describe quarantine
and uncertain commits separately.

## Component verification

Ten component tests cover real seven-byte stream queues, short reads, drained
EOF, `WouldBlock`, owner cleanup and reuse, cancellation at each copy chunk,
terminal read failures, invalid counts, 512-byte and 32-node exhaustion,
replacement at node capacity, rename node-order/case/path errors, editor bounds
and discard, and all 256 display byte values.

The production storage test `file_tools_commit_faults_keep_complete_old_or_new_namespace_without_lost_move`
adds 1,300 cases: copy to new/existing destination, move to new/existing
destination and editor save, under both cache modes, with success and failures
before/after every write/flush plus 128-byte torn writes at each write. Each
case checks acknowledgement, complete RAM rollback, quarantine, cache discard,
refusal of later writes without I/O and remount through the production decoder.
The existing corpus harness retains these images and checks them with the
independent host decoder; its manifest hashes the new component sources too.

Reproduce the focused checks with:

```sh
cargo test -p kernel --lib file_tools
python3 tools/test_storage_faults.py
```

The new command adapter uses the same copy/move fault cases and adds 260
single-line-edit cases without removing the original multi-edit cases: 1,560
file-tool images within the current 2,361-image corpus. The harness hashes both
new adapter sources. The independent decoder checks each resulting image.

The additive syscall changes no on-disk format or existing call semantics.
Rebuild kernel/runtime/shell together; older applications remain compatible.
Rollback removes the optional feature and new commands; saved files remain
ordinary GFS2 files. The shell checks feature compatibility before using call 62.

## Current implementation verification

The [AL/AM/AN merged full suite](VERIFICATION.md#october-19-alaman-merged-acceptance-and-roadmap-audit)
passed on clean `6be6680`, including the interactive file-tool acceptance in both
normal debug and release boots. The branch campaign below remains historical
evidence for the focused fault matrix.

`cargo xtask test` passed on clean implementation commit
`cfe5ad50b582fdffcbe44558d944cfaff71b97ef`. The complete command output is
`build/c2-close-full-test-ordered.log`. It includes 500 kernel library tests,
38 shell library tests, 74 xtask tests and ABI checks; actual guest storage,
network, SDK, allocation rollback, user/kernel protection probes, normal
console, recovery and session-restart acceptance all pass. The later evidence
update changes documentation only; no exact-head remote check is claimed.

Current retained evidence pointers:

- **Interactive storage/line tools and diagnostics:**
  `build/normal-evidence/1792429915708960000/normal-debug/` and
  `build/normal-evidence/1792430000171986000/release/` contain passed manifests
  and hashed `serial.log` transcripts. Both identify clean `cfe5ad5`, the pinned
  reference profile, image/firmware hashes and complete QEMU invocation.
  `tools/xtask/src/normal_boot.rs` requires each echoed command and its own exact
  response, including rejected mutations and unchanged read-back.
- **Manager ownership/revocation/reuse:**
  `kernel/src/file_tool_probe.rs` emits exactly
  `USER_FILE_TOOLS_OK identity=exact cancel=clean move=revoke frames=reclaimed`.
  The exact owner, request, scope and all command fields are tampered separately;
  failed completion preserves handles, successful move revokes both names across
  two owners, slot/generation reuse rejects old handles, and kill/reap restores
  frame counts. This does not inject request-ID counter exhaustion; the shared
  `request::tests::exhausted_sequence_never_wraps_or_reuses_an_id` tests that
  counter on the host.
- **Actual coordinator cancellation before publication:**
  `kernel/src/runtime.rs` submits an already killed/reaped command to the real
  `complete_vfs_request` entry and requires no VFS hash, completion counter,
  batch or frame change. Its marker is
  `USER_FILE_TOOLS_CANCEL_OK coordinator=stale-drop`. Both markers appear in
  `build/validation-evidence/1792429199396471000/serial-persistence-create/`
  and `build/validation-evidence/1792429217620482000/serial/`.
- **Interrupted copy/move/editor publication:**
  `build/storage-fault-evidence/1792428984212830000/manifest.json` records passed
  independent decoding of 2,361 images, including exactly 1,560 file-tool cases.
  It identifies clean `1c97264`; all hashed corpus sources still match `cfe5ad5`.
  `build/c2-close-storage-test.log` retains the command result. The unchanged
  original multi-edit cases remain alongside the new production line-edit cases.

Focused tests, formatting, strict Clippy for the kernel library and validation
kernel plus normal/validation shell, Markdown links, kernel dependency directions
and the frozen console checklist audit pass. The validation shell and init still
link within the unchanged eight-page and one-page RX budgets. Frequent trap
wrappers are outlined only in the shell; other applications retain their original
runtime code generation.

The global lexical unsafe inventory check is **not** green: its baseline already
predates starting `cc81b36` for `stream_probe.S`, `stream_probe.rs`, `vfs.rs` and
`tools/xtask/src/main.rs`, and it also needs the C2 source/context update.
`build/c2-close-unsafe-starting-context.log` records those pre-existing mismatches;
`build/c2-close-unsafe-diff.log` retains the complete current diff. The single new
unsafe block is the runtime syscall wrapper: inputs stay borrowed through the
trap, both ranges are copied into owned kernel buffers before parking, and an
empty argument never dereferences its pointer. A separate scoped read-only review
found no issue in that boundary. The shared inventory baseline was not silently
regenerated in this item worktree; coordinated baseline refresh remains open.

Earlier failed full-suite attempts are retained in
`build/c2-close-full-test.log` (init RX overflow from shared wrapper outlining),
`build/c2-close-full-test-retry.log` (lexical runtime-call wiring regression), and
`build/c2-close-full-test-final.log` (new proof markers declared in the wrong boot
order). Follow-up commits fix each issue. All original tests and budgets remain;
the successful run above requires the new exact markers at their actual phases.

The preceding campaign left network tooling open. This close-out adds it;
its fresh committed-source execution record will determine C2 completion.
The explicitly bounded copy-source and display profiles remain documented.

## Historical component-only evidence

`cargo xtask test` passed on clean implementation commit
`bffa2fb15c68190e0dfa36b5a282bd6aaa5e60ec`; the complete output is
`build/c2-filetools-full-test-retry.log`. It includes 341 kernel library tests,
15 shell library tests, 47 xtask tests, ABI tests, guest storage/network/SDK and
memory checks, six exact-address protection probes, and normal debug/release
console workflows. Those existing guest workflows do not exercise new file-tool
commands: this slice remains a component implementation.

Normal evidence manifests identify the clean tested commit and matching pinned
reference environment under
`build/normal-evidence/1792365834078650000/normal-debug/` and
`build/normal-evidence/1792365893144980000/release/`. The independent storage
corpus passed with 1,906 images, including exactly 1,300 file-tool cases, in
`build/storage-fault-evidence/1792365173065429000/manifest.json`.

The first full run is retained in `build/c2-filetools-full-test.log`. Its
`network-without-http` guest received the positive fixture's 65-byte response on
host port 18080 instead of the required connection error. The positive fixture
joins its server before this negative boot; another worktree's `xtask` listener
was subsequently observed on that shared port in
`build/c2-filetools-port-witness.log`. This is consistent with a concurrent
host-fixture collision. The retry passed without any source or evidence-contract
change; the failed manifest remains under
`build/validation-evidence/1792365359287009000/network-without-http/`.

Formatting, Markdown links, kernel dependency checks, the frozen console
checklist audit and `cargo clippy -p kernel --lib -- -D warnings` also passed.
The additional `--lib --tests` Clippy invocation still rejects the pre-existing
`drop_non_drop` at `kernel/src/permanent_dma.rs:102`, present in starting commit
`2baff7e`; its output is `build/c2-filetools-clippy-tests.log`. No lint or test
requirement was suppressed.
