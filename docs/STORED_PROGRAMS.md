# Storage-installed native utilities (C1)

Normal and validation images install three independently linked SDK programs in
`INITRD.GRD`, which the bootloader reads from the boot disk. Each has its own
exported workspace, vendored ABI/runtime, offline Cargo build and ELF. Sources
are in `userspace/programs`; generated workspaces remain in
`build/sdk-programs/{head,wc,hex}`. They have no registry dependencies and retain
the SDK's one-page RX/one-page RW linker assertions and guarded kernel stack.

| Shell command | Behavior |
| --- | --- |
| `head PATH` | First ten newline-delimited lines; long lines wrap at 80 bytes and empty lines display a space |
| `wc PATH` | Newline, ASCII-whitespace-delimited word and byte counts, including unterminated final words |
| `hex PATH` | Hexadecimal offsets and at most sixteen bytes per output row |
| `run NAME PATH` | Open a named installed executable and launch it with one path argument |
| `NAME PATH` | Launch any valid installed name absent from the built-in command table |

The image also installs `C2-NAMED.APP`, a second name for the real WC ELF, as a
normal-boot general-dispatch regression fixture. Its name is absent from shell
verbs/completion and kernel program selectors. The [C2 checklist](TERMINAL.md#c2-command-execution-acceptance-checklist)
maps the command criterion separately from the broader C1 gate.
For that separate C2 criterion, clean `cf141aa` debug/release and allocation-failure
gates pass; the linked C2 checklist's close-out record also retains aggregate-suite
VM deadline failures and the starting-source control. It does not claim a
full-suite pass on that revision.

For example, `write /USER/WORDS.TXT 'one two'` followed by `wc /USER/WORDS.TXT`
prints `lines=0 words=2 bytes=7`. The command also records a job; `ps`, `kill JOB`
and `wait JOB` use the existing process handles. `wait` reports a running child
without blocking; retry after completion. Relative input paths use the child's
inherited kernel directory scope. Quoted paths retain spaces. Programs close
input handles on success and read/output errors; terminal cleanup revokes any
remaining authority. Status 0 means success, 2 means I/O failure, 64 means invalid
usage, 78 means incompatible ABI and 101 means panic.

Output uses bounded console records, yielding after each record so the existing
single pending-output slot cannot overwrite a previous chunk. Terminal data
sanitization still replaces control/non-ASCII bytes with `?`; this is a printable
ASCII preview, not byte-preserving stdout or an interactive pager. `hex` exposes
original byte values. No utility receives the console-input or lifecycle handle.

## Storage and application compatibility

A stored file `NAME.APP` contains a 32-byte envelope followed by an ordinary
static ELF64 image:

| Offset | Bytes | Meaning |
| --- | --- | --- |
| 0 | 8 | ASCII `GAPP0001` |
| 8 | 8 | Exact little-endian ABI version (19) |
| 16 | 8 | Exact little-endian image layout (2) |
| 24 | 8 | Required optional feature mask (zero for these utilities) |
| 32 | remainder | ELF admitted by the production whole-image planner |

Names contain 1–16 ASCII alphanumeric, underscore or hyphen bytes and compare
case-insensitively. The complete GRD1 container is checked, including malformed
trailing entries and duplicate matching filenames; at most 64 entries are
admitted. Unsupported ABI/layout/features return `USER_ERROR_UNSUPPORTED_VERSION`
before executable-handle publication or frame allocation. Invalid envelope/ELF
returns invalid argument; absent names and exhausted tables return unavailable.
Metadata declares compatibility; it does not authenticate software. The ordinary
init/shell/SDK boot ELFs retain their existing format without this envelope.

The kernel borrows immutable boot-lifetime bytes. APP files are excluded from
the 512-byte mutable RamVfs file copy. This supports installed boot-disk programs,
not execution from mutable `/USER` or `/TMP`, an executable search path, package
installation, signatures or a dynamic loader. Rebuild/roll back kernel, runtime,
SDK utilities and the boot image together; no live process migration is defined.

## Additive ABI 19 interface

Optional feature value 2 advertises calls 54–55. Existing ABI records are unchanged:

- `executable_open(name)` (54) copies a bounded name and admits the stored image
  before publishing an EXECUTE-right-1 `Executable` handle. Each process has four
  executable metadata slots; its unified handle registry must also have room.
- `native_spawn(supervisor, executable, argument)` (55) requires the caller's
  exact lifecycle capability and executable metadata/registry authority. It
  copies one nonempty, at-most-64-byte printable ASCII argument before queuing.
  No normalization or truncation changes the selected name/path. All reserved
  syscall arguments must be zero.
- Existing `close_handle` (15) also closes executable handles. Spawn borrows the
  handle; the shell closes it after either successful or failed spawn. Closing
  it while a request is pending makes completion fail. Generations are shared
  across owners, spent on failed registration, and never wrap or reset on reuse.

Completion rechecks request identity, parent incarnation, copied argument and
executable authority before construction. The private process uses the existing
page/owner quotas and four guarded stack pages. Its entry receives the existing
token in RDI, a pointer to owned argument bytes in RSI and their length in RDX.
The argument sits above the initial stack pointer; RSP is 8 modulo 16 for the
SysV C entry, with a zero synthetic return slot. `_start` must never return.
No argument reference points into the parent's address space or storage parser.

A failed page allocation/map, startup copy or process-handle publication reclaims
the entire private address space. Only complete children become runnable. No task
grant, full process slots, canceled parent or stale completion creates a child.
Exit, fault and kill share the existing process cleanup; failed reap copy-out
retains the terminal slot and handle for a valid retry.

Call 55 remains a small adapter to the running process manager, using the
existing directory-scoped file API and console-record output. The separate
[complete native spawn interface](NATIVE_SPAWN.md) now connects explicit directory,
stdio streams, arguments/environment and initial budgets to the same manager
through optional call 63. These utilities accept both startup conventions.

## Acceptance checklist and evidence

This checklist expands the complete C1 item: “Launch at least three independently
built useful programs from storage. Test invalid ELF/ABI, every construction
failure, stale/wrong-rights handles and cleanup of all intermediate resources.”
The checklist applies to the installed immutable boot-disk storage profile above.
The separate [capability-explicit spawn item](NATIVE_SPAWN.md) retains its own
coordinator integration evidence; execution from mutable files is not required
by this item.

- [x] **At least three independently built useful programs.** `tools/xtask/src/programs.rs::build`
  exports HEAD, WC and HEX separately through `sdk::build_external_source`, each
  with its own local ABI/runtime, Cargo workspace, offline compilation and ELF.
  `programs::tests::utilities_process_empty_and_chunked_files` and
  `head_emits_lines_blanks_wrapped_records_and_unterminated_tail` check useful
  output, chunk boundaries, empty input and final unterminated lines.
- [x] **Launch those programs from storage.** `write_initrd` installs the three
  APP envelopes; the UEFI bootloader reads the initrd from the boot disk.
  `normal_boot::COMMANDS` drives real shell HEAD/WC/HEX launches in normal debug
  and release images, requires exact output from `/USER/NATIVE.TXT`, and reaps
  each with status 0. It also checks relative input paths and multiline HEAD.
- [x] **Invalid ELF and ABI.** `stored_program::tests::envelope_and_whole_elf_admission`
  checks truncated/malformed envelopes, incompatible ABI/layout/features and
  malformed/W+X ELF. Complete-container tests reject malformed tails and ambiguous
  names. `stored_program_probe::run` rejects BADELF/BADABI before handle/frame
  publication; normal debug/release shell transcripts require the distinct
  unavailable/unsupported-ABI replies and continue with valid launches.
- [x] **Every construction failure for this adapter.** The matrix below maps
  each fallible construction boundary to retained tests. Each utility traverses
  all ten physical allocation cutoffs and the late startup-copy, slot-full,
  incarnation-exhaustion and handle-publication failures in the real manager.
- [x] **Stale and wrong-rights handles.** `stored_program` host tests require both
  exact owner metadata and a correctly typed EXECUTE-right registry entry, reject
  closed/reused/foreign handles and nonwrapping generation exhaustion.
  `stored_program_probe::run` checks stale/foreign/wrong-kind handles, executable
  right 0, lifecycle right 0, close during pending launch, forged completions,
  replay and canceled/reused parents through the running manager.
- [x] **Cleanup of all intermediate resources, including exhaustion.** The real
  probe checks no unpublished child or process handle survives failure, pending
  requests clear and the parent becomes ready, exact allocated frames return,
  and owner registry/metadata remain consistent. All allocation cutoffs also
  check active-process and handle counts. Kill/reap checks failed status copy-out,
  retry and stale control; final owner cleanup clears executable metadata and
  restores frame/active-process baselines. Utility host tests require input close
  on read/write/close and oversized-read errors; normal transcripts require exact
  final allocator recovery after successful and failed commands.

### Construction failure matrix

| Boundary | Retained regression |
| --- | --- |
| Image/container/version admission | `stored_program` host tests; BADELF/BADABI/missing-name manager and shell probes |
| Executable metadata/registry capacity | `table_exhaustion_preserves_every_entry_and_reuse_denies_stale`, `registry_exhaustion_and_bad_image_publish_nothing`; real executable-table exhaustion |
| Executable/process handle generations and request IDs | `stored_program::tests::generation_exhaustion_never_wraps_or_reissues`, `process_handle` generation/collision tests and `request::tests::exhausted_sequence_never_wraps_or_reuses_an_id` |
| No task grant or no free process slot at completion | Stored probe passes `None`, then independently fills slots after admission while the owner's process-handle pool stays empty |
| Slot incarnation exhaustion | Stored probe sets the next slot to its terminal incarnation; launch fails without issuing an identity or allocating frames |
| Root/page-table/ELF/guarded-stack construction | `test-memory` injects cutoffs 0–9 for each actual HEAD/WC/HEX ELF; cutoff 10 succeeds and is reclaimed |
| Startup argument copy into complete private process | Stored probe uses the production completion/copy path with the unmapped stack guard as destination; no child/handle is published |
| Child process-handle publication | Stored probe fills the unified registry after admission; the fully built private address space is reclaimed |
| Closed executable, mismatched/replayed/canceled completion | Stored probe denies each, preserves the valid pending request after forgery, and denies old owner incarnations |
| Exit/fault/kill and terminal status copy-out | Shared supervisor cleanup probes cover exit/fault/kill; stored probe kills/reaps each image, preserves authority on failed copy-out and denies stale handles after retry |

PID exhaustion is unreachable with this adapter's four process slots and 255
nonzero PID candidates. After immutable ELF admission, mapping addresses and
permissions come only from the validated plan; recoverable physical allocation
failures are injected at every actual boundary. No recoverable allocation occurs
between successful process-handle publication and child-slot publication.

The new failure markers are required independently for HEAD, WC and HEX by
`cargo xtask test-memory`: `STORED_PROGRAM_FAILURES name=... startup=denied
slots=denied incarnation=denied frames_unchanged=true`. Existing required
`STORED_PROGRAM_ROLLBACK` and `STORED_PROGRAM_CLEANUP_READY` records remain.
All six criteria have retained local evidence from the clean committed-source
[close-out run](#october-19-c1-close-out). No criterion in this item remains open.

## Retained local verification

The [clean merged-source full run and criterion audit](VERIFICATION.md#october-19-aoapaq-merged-acceptance-and-roadmap-audit)
on `f89c9bd` supplies fresh passing evidence for every criterion above. The
historical branch paths and hashes below identify their original checkout;
those old close-out files are absent here and were not reverified. Current
acceptance uses the new memory and normal debug/release manifests and serial logs.

Host tests cover complete-container truncation, late-invalid/ambiguous entries,
ABI/layout/features, malformed/W+X ELF, executable and registry exhaustion,
non-wrapping generations, stale/foreign/wrong-kind/wrong-rights authority,
close/reuse, syscall bounds, quoting and utility I/O/cleanup failures.

`cargo xtask test-memory` boots the real manager/mapper and injects failure at all
ten physical allocation positions for **each** utility. It also exercises
executable-table and unified-registry exhaustion, child-slot/process-handle
exhaustion, missing task grant, closed executable at completion, canceled/reused
parent requests, failed reap copy-out and stale child control. Every iteration
checks exact allocated-frame recovery, live process count and registry ownership.
The final owner cleanup reclaims its still-open executable metadata. Markers and
serial are retained in `build/serial-memory.log` and `build/validation-evidence`.

`cargo xtask test-release` / the normal-boot portion of `cargo xtask test` drive
actual shell commands in debug and release normal images: three named launches,
exact output, relative paths, exit/reap, invalid ELF/ABI/missing name and missing
input. The final `mem` sample must equal the initial allocator baseline. The
normal evidence manifests distinguish working-tree development runs from clean
committed-source runs. Local results and tested commits are reported alongside
the retained manifests; the full gate is required before handing off this change. No remote CI, long-duration pressure or mutable-disk ELF
execution evidence is claimed here.


### Earlier bounded-slice result

This is the earlier branch record; its artifact paths identify that checkout.
The fresh worktree evidence is recorded in the close-out section below.

`cargo xtask test` passed on clean committed source
`de8f837dfaf586a3e80a4f8c996a4e3f83927c2e` using the matching
`genos-q35-tcg-v4` reference environment. The run includes host tests, storage
and network variants, standalone SDK execution, all three ten-position physical
construction cutoffs, six CPU protection probes, normal debug/release commands
and recovery-console operations. The normal transcripts require ordered
multiline HEAD output and exact final allocator recovery. The initial full run
on `f159700` failed because native `mode=normal` reused the held-init evidence
record; the follow-up introduces a separate typed/phase-checked native record
without relaxing the held-init grammar.

Local artifacts: `build/c1-full-test.log`, `build/serial-memory.log`,
`build/serial-normal-debug.log`, `build/serial-release.log`,
`build/serial-recovery.log`, `build/normal-*-manifest.txt`, and unique
`build/validation-evidence/*` manifests/serial. These identify commit, clean
status, image/serial hashes and the reference environment. Formatting, strict
Clippy for changed targets, dependency direction, documentation links and the
reviewed lexical unsafe inventory also pass. This is local evidence; no remote
check or broader C1 qualification is claimed. The later documentation-only
follow-up records this tested implementation revision.

## October 19 C1 close-out

**Implemented, local evidence.** The complete `cargo xtask test` passed (exit 0)
on clean committed source `d79a63fdfd4948e6774a96ec4abcfc272ffe204b` using the
matching `genos-q35-tcg-v4` environment. This historical branch record describes
the documentation-only close-out at `2345168`, which changed no executable source
from that tested commit; it is not a full-suite result for later merges. All six
checklist criteria above are complete for the immutable boot-disk application profile; no external
hardware, reviewer or wall-clock dependency blocks this item.

The run passed 644 host Rust tests, storage/serial and both network variants,
standalone SDK execution, all thirty stored-utility physical construction
cutoffs, the added direct completion-failure probes, 16 protection-harness tests
and all 52 live CPU protection probes. Normal debug/release command campaigns,
recovery-console operations, all three session-failure cases, ten session-recovery
harness tests and both live recovery fixtures also passed, followed by seven
scripting-harness tests and all ten normal/validation scripting cases. No tests,
budgets or required markers were weakened or skipped.

Historical branch evidence (absent from this merge checkout):

- Complete output: `build/c1-programs-qualification/full-test.log`, SHA-256
  `fb793308f4611d1517d1b23ff6cc48762fa687432610b26c4abc91f3de19975b`.
- Index: `build/c1-programs-qualification/evidence-index.json`, SHA-256
  `b09bb35aae72d1149e5eb5aef2d1bd02b8b6fa06818ac4d0f15f272f219c9b40`.
  All 94 manifests identify clean `d79a63f` and passed status (aggregate/profile
  manifests are included, so this is not 94 independent cases). The 304 recorded
  hashes of retained artifacts were checked against their files. The index also
  records the three distinct utility ELF hashes. Build-image hashes remain
  identity records where the harness removes temporary image copies.
- Real construction/cleanup serial and manifest:
  `build/validation-evidence/1792432493161102000/serial-memory/`.
  It requires `STORED_PROGRAM_FAILURES` and ten-cutoff rollback records for each
  of HEAD, WC and HEX, plus the unchanged cleanup record.
- Actual normal command serial and manifests:
  `build/normal-evidence/1792432967383523000/normal-debug/` and
  `build/normal-evidence/1792433060475332000/release/`.
  Both require the three programs' exact output, invalid ELF/ABI rejection,
  successful exit/reap and final allocator recovery.

Targeted development checks also passed: seven stored-program/ABI host tests,
six utility host tests, `cargo xtask test-memory`, formatting, strict Clippy for
xtask and the validation/memory-fault kernel binary, dependency directions and
Markdown links. The repository-wide lexical unsafe inventory check reports
source-context drift already present at the starting commit, plus changed probe
context. No unsafe construct in the three changed Rust files differs from
`1221cb7`; the stale inventory baseline was not rewritten as part of this item.

The test seam is private: production completion always supplies the fixed startup
stack address, and syscall input cannot choose the validation destination. The
application ABI, APP format and normal launch behavior are unchanged. Revert the
source and required-marker changes together to roll back the additional checks.
The separate [explicit-spawn contract](NATIVE_SPAWN.md) now has coordinator and
runtime evidence. Mutable-file executable loading, signed packages, long-duration
qualification and remote CI acceptance remain separate work; this checkbox does
not close the containing C1 gate or promote the release level.
