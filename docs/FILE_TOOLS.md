# Bounded file-tool components (C2 partial)

`kernel::file_tools` supplies host-tested components over the production
`RamVfs` and C1 byte-stream interface. They are not dispatched by the interactive
shell or exposed through syscalls. Existing `cat`, `write`, `append`, `stat` and
`mem` commands retain their documented behavior in [TERMINAL.md](TERMINAL.md).
No new console command or application ABI is advertised by this slice.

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
fixed 512-byte buffer; admission/accounting for multiple runtime jobs is still
required before exposing this component to processes.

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
other writers between opening an editor and publication: conflict policy remains
part of future runtime integration.

## Viewing and diagnostics

`TextView` reads bounded caller buffers, preserves LF and replaces every other
control/non-ASCII byte with `?`, matching the terminal display profile. It does
not emit terminal escape operations. `Usage::read` reports live RAM namespace
nodes, their limit, total file payload bytes and the per-file limit. These counts
are not disk free-space, storage health or a durability acknowledgement. The
existing `/STORAGE.STATUS` and [storage contract](STORAGE.md) describe quarantine
and uncertain commits separately.

## Local verification and remaining integration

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

Shell/syscall dispatch, process namespace/handle admission, source and destination
handle identity after rename, editor conflict policy, scheduler cancellation and
per-process staging quotas still require implementation. Real Ring 3/QEMU
copy/move/editor workflows, interactive editor commands and reviewed ping/DNS
tools remain open. Host component tests do not close the C2 roadmap criterion.
This change adds no unsafe code, external dependency, on-disk format or ABI change;
rollback is removal of the component and its unused VFS rename entry point.

## Retained local evidence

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
