# Bounded file tools (C2)

The interactive Ring 3 shell now dispatches `cp SOURCE TARGET`,
`mv SOURCE TARGET`, `edit PATH LINE TEXT`, `addline PATH TEXT` and
`delline PATH LINE`. These are bounded file operations, with one-based lines,
printable ASCII/LF editing, 512-byte files and the existing 32-node namespace.
`mv` replaces an existing file; directory moves are unsupported. Copy can read
any file admitted by the process directory scope; every destination and every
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

Network diagnostics remain open. The existing process-owned UDP interface is
sufficient to build DNS tooling, and a private boot-only kernel helper sends
ICMP echo, but neither is currently a user-facing `dns`/ICMP `ping` command.
ABI call 0 returns a constant. These are remaining implementation/review criteria,
not an unavailable-hardware or independent-human-review blocker.

## Acceptance checklist and retained evidence

This enumerates the whole roadmap sentence, including its conditional network
clause. Existing evidence is historical unless the tested commit is identified.
New production guest workflows require the committed-source gate below.

- [x] **Copy around real storage/stream interfaces:** `file_tools_tests` exercises
  real VFS reads and seven-byte `StreamPool` queues, partial reads, EOF,
  `WouldBlock`, cancellation, terminal failures and owner cleanup/reuse.
  `file_tool_command_tests` adds the production command adapter, cwd/root checks,
  file/node exhaustion and failed-publication preservation. Active Ring 3
  dispatch is implemented; its new normal transcript is awaiting execution.
- [x] **Atomic file move/rename:** real `RamVfs::rename_file` replaces without an
  extra node, including at full namespace capacity. Existing component tests
  cover node order, same-file/case aliases, invalid parents and non-files. The
  storage fault test covers old-or-new remount and acknowledged RAM rollback.
  New `file_tool_probe` checks exact requests, failed-completion handle retention,
  cross-process revocation, stale generations, kill/reuse and frame recovery;
  committed guest execution is awaiting verification.
- [x] **Text viewing:** `TextView` covers all 256 data bytes. Active `cat` reads
  owned file handles and console admission sanitizes data. Historical terminal
  interleaving evidence is in [TERMINAL.md](TERMINAL.md).
- [x] **Text editing:** component tests cover replace/delete/append, terminators,
  invalid text/lines, discard and overflow. The production adapter additionally
  rejects binary files and preserves the full namespace on failed edits.
  New Ring 3 normal transcript steps are awaiting execution.
- [x] **Diagnostics through real interfaces:** existing `stat`, `mem`, `net` and
  `/STORAGE.STATUS` report file metadata, per-open allocator samples, network
  configuration and explicit persistent quarantine/acknowledgement state.
  Existing normal transcript and storage fault tests retain their proofs.
- [ ] **Conditional DNS tool:** implement a bounded hostname/query/response
  command over the existing owned UDP interface, with malformed-packet, timeout,
  quota and cleanup tests and NIC/no-NIC guest transcripts. Current
  `userspace/shell/src/dns.rs` handles the validation `example.com` query only;
  it is not an interactive DNS tool.
- [ ] **Conditional ICMP ping:** no reviewed userspace ICMP interface exists.
  `kernel/src/socket.rs` admits only UDP/TCP and the boot-only kernel echo helper
  is not an application interface. Establish that interface and its review,
  packet/time budgets, cancellation and guest tool evidence before offering
  ICMP. This is remaining implementation/review work, not a physical-hardware
  or multi-day-run blocker.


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
file-tool images plus the original 606-image corpus. The harness hashes both
new adapter sources. The independent decoder checks each resulting image.

The additive syscall changes no on-disk format or existing call semantics.
Rebuild kernel/runtime/shell together; older applications remain compatible.
Rollback removes the optional feature and new commands; saved files remain
ordinary GFS2 files. The shell checks feature compatibility before using call 62.

## Current implementation verification

Focused file-tool tests, all shell library tests, xtask contract tests and strict
Clippy for kernel library plus validation kernel/shell targets pass locally.
The validation shell links at 32,215 bytes of text/rodata (limit 32,768); bounded
copy loops and shared syscall/command wrappers retain the eight-page bound.
Full committed-source QEMU verification and the expanded independent storage
corpus are pending. Network tools remain planned, so the original item stays
Partial even after file-command verification.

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
