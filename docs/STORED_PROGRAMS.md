# Storage-installed native utilities (C1 bounded slice)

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
Clean `cf141aa` debug/release and allocation-failure gates pass; the linked
close-out record also retains aggregate-suite VM deadline failures and the
starting-source control. It does not claim a full-suite pass on that revision.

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

This is a small adapter to the running process manager. It does **not** integrate
[`native_spawn::Coordinator`](NATIVE_SPAWN.md), whose explicit directory, stdio
streams, multi-argument/environment and caller-selected budgets remain separate
work. File opening remains the existing directory-scoped API, and output remains
the existing console-record API. The broader C1 spawn/stream gate stays open.

## Retained local verification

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


### October 19 local result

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
