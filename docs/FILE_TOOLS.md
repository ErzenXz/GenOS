# Bounded file tools (C2)

The interactive Ring 3 shell now dispatches `cp SOURCE TARGET`,
`mv SOURCE TARGET`, `edit PATH LINE TEXT`, `addline PATH TEXT` and
`delline PATH LINE`. These are bounded file operations, with one-based lines,
printable ASCII/LF editing and a 1 MiB limit on the reference disk.
Line edits target `/USER`. Copy can read files admitted by the process directory
scope and write to `/USER` or the [session volume](STORAGE.md#session-volume).
`mv` renames or replaces a file within a single writable volume. `cat`, `stat`, `mem`, `net` and
`cat /STORAGE.STATUS` provide viewing and diagnostics.

Call 62, negotiated with optional ABI 19 feature `USER_FEATURE_FILE_TOOLS` (8),
copies and validates all arguments before parking the process. The coordinator
checks the exact owner incarnation, request ID, scope and command before any
mutation, resolves every original traversal component against the VFS, then
runs `file_tool_command::Command::apply` in the scoped snapshot/commit adapter.
One parked request per process and one executing coordinator command bound
staging; no heap allocation, temporary namespace node or extra handle is used.
The coordinator copies between packed extents and splices edited lines in place. The standalone 8 KiB staging helpers described below remain available to bounded callers. Process death before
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


The shell also dispatches `dns [--aaaa] NAME [SERVER_IPV4 PORT]` over owned IPv4 UDP and
`ping IPV4` over owned ICMP echo sockets. The [bounded protocol decision](adr/0020-bounded-console-network-diagnostics.md)
records the interface, budgets, source review, cancellation and compatibility.
ABI call 0 still returns a constant. Every criterion below has retained local
evidence in the [October 20 close-out record](#october-20-c2-close-out-execution-record).
C2 is implemented for this bounded reference profile; no remote integration or
broader network/storage qualification is implied.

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
- [x] **Conditional DNS tool:** `dns NAME [SERVER_IPV4 PORT]` uses owned UDP.
  Nine codec/transport-seam tests cover malformed/truncated/foreign replies,
  hostname/packet exhaustion, open failure, timeout and every acquired-handle
  exit path. The current full NIC transcript requires the local UDP witness,
  exact answer, wrong-transaction rejection, timeout and successful reuse;
  the no-NIC transcript requires refusal and continued prompt service.
- [x] **Conditional ICMP ping:** `ping IPV4` sends real socket protocol 3 echo.
  Actual `NetworkStack` and `SocketSet` tests cover wire identity, malformed/
  truncated/foreign packets, failed transmit, deadlines, cancellation, delayed
  replies, socket/tag exhaustion and reuse. The real manager probe checks all
  ten request authority fields and shutdown/close/kill/slot reuse with exact
  frame recovery. A scoped read-only source review found no blocker; this is
  not independent human review. Full NIC/no-NIC transcripts retain echo
  success, no reply, cleanup/reuse and unavailable-device behavior.


## Copy and publication

`FileReader` borrows real VFS file bytes immutably through collection, so an
in-flight file copy cannot observe concurrent source mutation. `CopyJob::poll`
does one read of at most 32 bytes through a supplied bounded reader, including
`FileReader::read` or `StreamPool::read` with its exact owner's registry. It
retains short reads, retries `WouldBlock` and requires drained EOF before
`finish` returns an owned `FileBuffer`. An 8 KiB input needs a final one-byte
EOF probe; a larger input fails with `NoSpace` rather than publishing a prefix.
An invalid returned count or a terminal read error retires the job and clears
staging. A completed or retired job performs no more reads.

Cancel clears staging and prevents publication. Dropping an unfinished job
discards its private buffer. Neither path creates a temporary VFS node, truncates
an existing destination or owns a handle. The caller retains ownership of stream
handles and readiness registrations and must close/cancel them on its normal
cleanup path. Stream input already consumed is not rewound. Each job contains a
fixed 8 KiB buffer. The persistent shell copy uses the arena directly and does not allocate this buffer. Arbitrary process-visible streaming copy jobs are not exposed.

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
terminal read failures, invalid counts, 8 KiB and 32-node exhaustion,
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

### October 20 C2 close-out execution record

`cargo xtask test` passed on clean implementation commit
`1e36fdcfeb0eda7ce28172cc2b00ff41048f7c3d`. The complete output is
`build/c2-network-full-test-final.log`, SHA-256
`0c5008ee4dfffed163b9ad41eee8930e6cbb4346188452e5c97840bd53a99b08`.
It includes 512 kernel tests, 46 shell tests, 79 xtask tests, ABI checks,
storage and network boots, SDK, physical allocation rollback, protection
probes, normal debug/release consoles, recovery/session failures, scripting
and the final console workflow. All existing tests and budgets remain intact.
The subsequent close-out commit updates documentation only.

| Criterion | Retained local evidence on the close-out source |
| --- | --- |
| Copy and atomic move/rename | `file_tools_tests`, `file_tool_command_tests`, both full normal transcripts below, and all 1,560 independently decoded file-tool fault cases |
| Sanitized text viewing and ASCII line editing | `TextView` all-byte tests, editor bounds/negative/cleanup tests, actual `cat`/`edit`/`addline`/`delline` replies, failed-line preservation and later successful reuse in both full transcripts |
| File/storage/memory/network diagnostics | Full `stat`, `mem` and `net` transcript assertions; required validation storage-status visibility and production quarantine/remount fault tests; per-open memory samples and exact post-job reclamation |
| Interactive DNS | Nine shell DNS tests, deterministic host UDP response witness, full release success/wrong-ID/timeout/reuse, and full debug no-NIC refusal |
| Real ICMP echo and reviewed interface | `network::tests::icmp_echo_*`, owned-socket capacity/authority tests, the exact manager marker below, full release reply/no-reply/reuse and debug no-NIC refusal; [interface decision and source review](adr/0020-bounded-console-network-diagnostics.md) |

Fresh full normal command acceptance is retained under
`build/normal-evidence/1792457579877451000/normal-debug/` and
`build/normal-evidence/1792457652477879000/release/`. Both passed manifests
identify clean `1e36fdc`, `genos-q35-tcg-v4`, exact image/firmware hashes,
QEMU invocation and hashed serial transcripts. The release manifest also
records `dns_fixture_replies=3`: two positive responses and the intentionally
foreign transaction. The silent-name fixture never sends an answer. These
checks use no upstream DNS service. The existing full command workflow also
executes every file tool and diagnostic; the separate focused command does
not replace this full acceptance.

`python3 tools/test_storage_faults.py` passed again on clean `1e36fdc`:
`build/storage-fault-evidence/1792458152646089000/manifest.json` records
2,361 independently checked images, exactly 1,560 file-tool cases and matching
source hashes. Command output is `build/c2-network-final-storage.log`.
The original close-out corpus on clean `6a994e2` is separately retained at
`build/storage-fault-evidence/1792456573655240000/manifest.json`.

The exact production manager marker is
`USER_SOCKET_REQUEST_AUTHORITY_OK protocols=3 forged=10 cleanup=shutdown,close,kill reuse=denied frames=reclaimed`.
It is required once, in order, by the validation contract and retained in
`build/validation-evidence/1792456904624930000/serial-persistence-create/`
and `build/validation-evidence/1792456923703573000/serial/`.
`socket_request_probe.rs` exercises the real manager; `network_tests.rs`
exercises actual transport with memory Ethernet. The shell FakeTransport tests
prove application cleanup branches, not process death by themselves.

For focused reproduction, `cargo xtask test-diagnostics` executes the current
network assertions, including AAAA selection added for N2.1. The historical
run below predates AAAA; [current evidence](evidence/n2-icmp-dns/README.md) records
the continuation. The earlier focused command executed ten
network assertions with startup ordering, command echoes, a fresh challenge,
quiet-policy checks and the unchanged 120-second deadline. It passed on clean
`b7cc44d` in `build/normal-evidence/1792456747288728000/diagnostics-debug/`
and `build/normal-evidence/1792456837054723000/diagnostics-release/`.
`build/c2-network-diagnostics-test.log` records that focused run. Its old final
console summary incorrectly described the full workflow; `1e36fdc` corrects
only that summary. The focused manifests/transcripts identify their actual
scope; full acceptance is the later run above. Harness tests prove default/full
workflows still require every original command and focused completion cannot
accept pre-echo replies or run past its boundary.

Formatting, Markdown links, kernel dependency directions, kernel library/tests
and xtask strict Clippy, shell library strict Clippy, and the validation shell
target check pass. Logs include `build/c2-network-kernel-xtask-clippy.log`,
`build/c2-network-shell-lib-clippy.log` and `build/c2-network-shell-clippy.log`.
The broader shell **test-target** strict Clippy still rejects three existing
`byte_char_slices` expressions in `parser.rs`, present at starting `c28a542`
lines 538, 540 and 546; its failed output is retained separately in
`build/c2-network-final-clippy.log`. No lint was suppressed. The lexical unsafe
inventory also predates the starting source: `build/c2-network-starting-unsafe.log`
records that mismatch, and `build/c2-network-current-unsafe.log` retains the
current diff. The new shell ABI-page borrows and single-threaded wrapping query
ID were reviewed; the shared inventory baseline was not broadly refreshed here.

Earlier full attempts on clean `6a994e2` hit the unchanged 60-second validation
deadline while progressing through generation/headless probes; their new exact
authority markers passed. Logs are `build/c2-network-full-test.log` and
`build/c2-network-full-test-retry.log`. The first normal attempt also expired
during existing job commands, before file-tool execution, in
`build/c2-network-normal-test.log`. Host load observations were high (including
an executed `uptime` observation of 184.96), with retained samples in
`build/c2-network-host-load.log`. The complete later run passes after load falls;
no deadline, assertion or existing workload was weakened.

All seven C2 criteria are implemented with local evidence. The declared file
size/node, stored-source-copy, display-layout and ASCII limits remain visible.
Larger storage/streams, exact blank-record display, DNS CNAME/EDNS/TCP/DNSSEC,
IPv6 echo, RTT statistics and broader security/hardware qualification are
follow-up scope, not implied by this bounded completion.

### Earlier implementation campaign

The following records are historical and superseded for current-source
acceptance by the October 20 run above.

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

Historical retained evidence pointers:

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

The preceding campaign left network tooling open. The October 20 close-out
implements and verifies it. The bounded copy-source and display profiles remain
documented.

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
