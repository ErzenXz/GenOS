# GenOS terminal

The active interface is the Ring 3 serial shell. Normal builds keep development
syscall/keystroke tracing out of the interactive session. Startup and failure
messages remain available; `validation-boot` retains the detailed proof trace.
Start with `make run`. This enables QEMU user networking and writes to
`build/genos-data.img`. See the [offline candidate profile](CONSOLE_RELEASE.md)
for the separate no-NIC test and backup procedure. This serial-only QEMU session does not capture the mouse.
To quit the emulator, press Control+A, release both keys, then press `x`. These
are host emulator controls, not a guest shutdown command.
This stops QEMU immediately. It does not wait for guest services, drain the
device cache or prove that recent file writes survived. The shell's guest
`shutdown` and `reboot` commands use the [ordered power path](GUEST_POWER.md);
do not treat closing the VM window,
Control+A then `x`, QMP `quit` or a test harness's `terminate()` as such a
command. After an unexpected host stop, use the documented storage inspection/
recovery path before assuming the latest mutation was durable. The explicit
QMP `guest-shutdown` event required by the malformed-kernel-ELF test proves only
that loader rejection asked the guest to stop; it is not a normal shell session
shutdown or a filesystem durability proof.

The input line is capped at 80 printable ASCII bytes. Left/Right, Home/End,
Backspace and Delete edit around a cursor; Up/Down traverse eight remembered
commands and restore the unfinished line when returning to the newest slot.
Tab extends a unique or shared prefix of built-in command names; it does not
complete paths. Escape alone cancels the current line after a short prefix
timeout; Control+C also cancels when the host terminal forwards that byte.
Unknown escape sequences are dropped, and an incomplete sequence cannot submit
the line. The shell enables bracketed paste and converts pasted newlines/tabs
to spaces; a paste over 512 bytes cancels and discards the rest through its end
marker. A host terminal that ignores bracketed-paste negotiation sends raw
newlines as Enter, so paste one line at a time in that environment.

The serial renderer uses ANSI cursor movement for edits and background-output
redraw. A basic log viewer may show those control bytes literally even though
the actual terminal presents one editable line. Control+A is reserved by QEMU's
default serial multiplexer; use the Home key for shell navigation in `make run`.
Type one command and press Enter. Commands support single/double quotes and backslash escapes; pipelines and
redirection use the separate bounded [native pipeline interface](PIPELINES.md).
While a foreground pipeline runs, Ctrl-C interrupts all its stages and returns
status 130. Other keys go to a waiting foreground member or are discarded.
The normal shell retains up to two [background pipelines](JOBS.md#normal-shell-background-pipelines)
with file output, subject to stream and process limits. Create the output
file first. Opening `>` can truncate it even if launch later fails. Use
distinct input and output files. A finished pipeline occupies its slot until
collected. A timeout leaves its ID available.
The initial working directory and namespace root are `/`.

| Command | Behavior |
| --- | --- |
| `help` | Bounded usage lines for every available command |
| `status`, `uptime` | Show uptime in logical seconds. `status` also prints the current directory, storage and memory records, child quota, jobs and pipeline status |
| `source PATH` | Run a [bounded script](SCRIPTING.md). Each shell launch also tries `/USER/STARTUP.SH`. Inspect this file before booting a recovered disk |
| `history`, `history clear` | List the last eight commands oldest first or clear the shell recall buffer. Serial output and captured transcripts persist |
| `bg PIPELINE > FILE`, `jobs` | Launch a native pipeline with file output or inspect running, paused and finished records |
| `fg ID`, `cancel ID` | Wait in the foreground or cancel a pipeline. Both collect the final report and release its slot |
| `pause %ID`, `resume %ID`, `stop %ID` | Suspend, resume or cancel and collect an entire pipeline |
| `waitfor %ID TICKS` | Collect a completed pipeline or keep the record after 0–1000 one-tick sleeps |
| `upper`, `lower`, `match TEXT` | Pipeline stages for ASCII case conversion and literal line selection |
| `head PATH`, `wc PATH`, `hex PATH` | Launch independently built [storage utilities](STORED_PROGRAMS.md); track/reap them as jobs |
| `run NAME PATH` | Launch a named immutable installed APP with one path argument |
| `NAME PATH` | Resolve any other valid name in the installed APP namespace; built-ins take precedence |
| `exit [CODE]` | Exit this shell (default status 0, decimal 0–255); stop its jobs and start a fresh shell within the boot-local restart budget |
| `shutdown`, `reboot` | Trusted local console only: stop services/jobs, reset networking, seal and drain storage, then request reference-VM power-off/reset; failure enters read-only inspection |
| `clear` | Clear the serial screen and move the cursor home |
| `uname` | Version, architecture and experimental ABI |
| `echo TEXT` | Print text |
| `net` | Report whether network configuration is available; no new ping |
| `space` | Show persistent bytes used and free, the per-file limit and remaining VFS nodes. Also included in `status` |
| `mem` | Read allocator counters and consistency from `/MEMORY.STATUS` |
| `pwd` | Print the kernel-owned working directory |
| `cd [PATH]` | Change to a directory (default `/`) and print its path |
| `ls [PATH]` | List the working directory or the specified directory |
| `cat PATH` | Read a file |
| `stat PATH` | File information |
| `touch PATH` | Create a missing file |
| `write PATH TEXT` | Replace file contents |
| `append PATH TEXT` | Append exact text, without an automatic separator |
| `mkdir PATH` | Create a directory |
| `rm PATH` | Remove a file or empty directory |
| `run init` | Start the built-in example process |
| `run init hold` | Keep the example running for lifecycle testing |
| `ps` | Show jobs owned by this shell, including paused jobs and exit codes for terminated jobs |
| `pause JOB`, `resume JOB` | Pause or resume CPU dispatch for an owned child. Timers and admitted I/O can still complete |
| `inspect JOB` | Show the selected child’s task, PID, state, exit details and preemption count |
| `stop JOB` | Kill and collect an owned job, including a paused child. A child that already finished keeps its exit result |
| `pause all`, `resume all`, `stop all` | Apply the action independently to pipelines and process jobs |
| `waitfor JOB TICKS` | Try to collect a child immediately, then retry after up to 0–1000 one-tick sleeps. A still-running child keeps its handle and slot |
| `reap` | Collect all finished process jobs, print each result and free their job slots |
| `quota [N]` | Query/select the kernel child-record admission limit (0..8); zero denies launches, and occupied records prevent shrinking below their count. See [C5 quotas](CONSOLE_WORKFLOW.md#actual-quotas). |
| `kill JOB` | Stop the named shell job |
| `wait JOB` | Reap a finished job and print its state and exit code; report if it is still running |

Command parsing admits at most 80 printable ASCII bytes and 16 words. Spaces
separate words outside quotes. Single quotes preserve their contents literally;
double quotes and unquoted text let a backslash escape the next byte. Adjacent
quoted/unquoted fragments form one word. Empty quoted arguments are preserved;
`echo ""` produces no text (the console rejects zero-length writes), while
`write` still requires nonempty text.
There is no variable, wildcard or command expansion. Echo/write preserve spaces
between text words. An unmatched quote or trailing backslash rejects the entire
line before dispatch; word-budget exhaustion likewise leaves files/jobs unchanged.
For example, `write '/USER/NOTE.TXT' "two  words"` writes two spaces between words.
Quoting does not grant pathname authority: quoted `..` follows the same kernel
directory traversal rules as unquoted input.

`wait` prints `reaped job N exited status=0` for a successful child or, for
example, `reaped job N killed status=137` after `kill`. `ps` prints status only
for terminated jobs; a running job has no exit code yet. Reaping frees its job
slot; a repeated wait reports `job not found`. These are child lifecycle codes,
not a shell-wide `$?` variable or built-in command return-status contract.

`exit` uses the existing process-exit syscall; it grants no authority over other
sessions or machine power. The kernel replaces its designated terminal shell after
exit or a terminal fault, with fresh console and lifecycle handles. All shell-owned
jobs stop; line, history and job numbering start fresh; the working directory starts at `/` before startup commands. The boot's `/TMP` namespace
and `/USER` mount remain available. This is a shell restart, not a new boot, storage
flush, or durability acknowledgement. The serial decoder also drops pending escape
state when the shell terminates.

There are at most three replacement attempts per boot, including failed allocations;
success does not refill the budget. `SHELL_SESSION_RESTART_EXHAUSTED limit=3` or
`SHELL_SESSION_RESTART_FAILED policy=stop` reports why replacement stopped. The
serial path then disables paste mode and enters a shell-independent recovery
console with read-only inspection. Its `recovery>` prompt supports `help`, `status`, `ls`,
`cat /PATH` and hex `export /PATH` against the mounted RAM namespace.
`mount readonly` can replace `/USER` with a validated read-only media snapshot;
failed attempts preserve the previous view.
`backup` captures the bounded logical `/USER` volume. Check the end marker,
length, structure and checksums before relying on the capture. For v4 use
`restore begin N` with the exact decimal byte count including external data.
The v3 fixed-length form is `restore begin`. Neither includes session files. Explicit one-use
local-console authorization admits a staged snapshot restore or conservative
alternate-slot repair; ordinary writes remain sealed afterward.
See [serial recovery](SERIAL_RECOVERY.md) for authorization, transfer/checksum
framing, interruption outcomes and offline raw-image tooling. Recovery does not
restart services or control power.
Restart qualification includes nonzero exit and a fixture-only real Ring 3 UD2
fault into usable replacement commands, exact frame reclamation and read-only
inspection after restart exhaustion or failed replacement allocation. Other CPU
fault classes and sustained mixed failures remain unqualified.

Use `/USER/` for files that must survive a reboot. Its per-file limit is
1 MiB and all persistent files share 2 MiB on the standard disk. Use `/TMP/` for temporary files. The kernel shares 2 MiB of
RAM in 4 KiB blocks across 1,024 entries and allows up to 1 MiB per file.
`/TMP/SESSION.TXT` is a separate read-only seed. `space` reports persistent
capacity and shared VFS nodes, not free session blocks. These files survive
shell replacement and disappear on reboot. The pathname budget is 64 bytes. Paths are case-insensitive and accept ASCII
letters, digits, `.`, `_` and `-` within components. Relative paths start at the process working directory;
absolute paths start at
its kernel-owned root. `.` stays in the current directory and `..` walks to its
parent. Traversal above the root fails rather than clamping to `/`; even a later
component returning below the root cannot rescue an escape attempt. Intermediate
components must name existing directories, so `FILE/../OTHER` and
`MISSING/../OTHER` fail. Duplicate separators, trailing separators and spaces
in names are rejected.

`cd` opens a directory through the same kernel/VFS boundary as other commands,
then asks the kernel to retain that validated directory as this process's cwd.
The shell closes the temporary handle on success and failure. The kernel owns
both the immutable namespace root and working directory; shell text decoding
and pathname spelling cannot widen them. A supplied file, forged handle or
closed handle cannot set cwd. Resolution checks directories in the VFS before
file access or mutation. The current shell's root remains `/`; no user command
installs a narrower root. No symlinks or directory rename exist. Directory
identity is currently a bounded path, so removing/recreating a directory at
that path does not retain a distinct old inode identity. A missing cwd denies
relative access; an absolute `cd /` can recover.

`/MEMORY.STATUS` is reserved and read-only. Job numbers come from `run`/`ps`, not
the task ID or runtime PID.

The current encoding profile is **printable ASCII** for command input, file
names and display data. Filename comparison folds ASCII letter case under the
canonical path policy; no Unicode normalization or locale-specific comparison
is offered. When `cat` reads file bytes, LF separates displayed lines; every
other control byte, DEL and byte above `0x7e` displays as `?`. Console syscalls
apply the same substitution before data reaches presentation, and the serial
output sink applies it again. Only explicit presentation operations (clear,
input redraw and paste-mode negotiation) emit terminal control sequences.
Displayed file/process data therefore cannot clear
the screen, reposition the cursor or manufacture input through an escape byte.
An asynchronous output line temporarily clears the visible prompt and redraws
the shell-owned pending input afterward. The pending command is never executed
because output arrived. Encoding, editing and completion are intentionally
bounded; filename completion and full terminal-emulator compatibility
are separate work.

## A small end-to-end check

```text
help
mem
write /USER/TEST.TXT hello
cat /USER/TEST.TXT
run init hold
mem
ps
kill 1
wait 1
mem
clear
echo terminal ready
```

Use the actual printed job number if it is not 1. Memory usage should rise while
the example is live and return after teardown. `mem` counts managed physical
frames, including page tables; it is not total hardware memory or a per-process
memory profiler. See [the memory contract](MEMORY.md).

## Scope

This remains an experimental console OS, not a complete everyday shell. Mutable
storage executable loading, executable search paths, general interactive job control and broader terminal escape compatibility remain future
work. Shutdown/reboot are limited to the [documented reference power contract](GUEST_POWER.md).
The graphical UI remains deferred behind foundation
correctness. Familiar command names describe their documented operations; they do
not imply Linux/POSIX compatibility.

Normal acceptance uses these same visible echoes and outputs to check help,
network configuration, read-only memory diagnostics, canonical paths, process
cleanup, persistent file I/O and clear/redraw behavior. It rejects development
trace leakage and missing or out-of-order responses. The separate validation suite
continues to prove the lower-level mechanisms with detailed serial evidence.

[Native pipelines and redirection](PIPELINES.md) execute through interactive shell
dispatch within their fixed stage/stream budgets. The separate cooperative executor
is host-tested. The [bounded scripting language](SCRIPTING.md) executes `source`
and optional guest startup configuration with variables, status branches and loops;
its exclusions include native launch and pipeline/redirection syntax. Native Ctrl-C
interrupts the foreground pipeline. The shell owns the console throughout.
See [C3 job control](JOBS.md) for the remaining delegation work.

### Using the normal shell

The following commands create a file, select the lines containing `build`,
convert them to uppercase and save the result. Use the number printed by
`bg` if a previous job has already used ID 1.

```text
touch /USER/NOTES
addline /USER/NOTES "build kernel"
addline /USER/NOTES review
touch /USER/RESULT
bg cat < /USER/NOTES | match build | upper > /USER/RESULT
jobs
fg 1
cat /USER/RESULT
```

The result contains `BUILD KERNEL`. Use distinct input and output files.

For a larger session file, `gen` produces 1,024 bytes. These commands
create a copy, rename it and show the stored length.

```text
touch /TMP/RAW
gen > /TMP/RAW
cp /TMP/RAW /TMP/COPY
mv /TMP/COPY /TMP/RESULT
stat /TMP/RESULT
```

Use the process job number from `ps` with `pause` and `resume`. A paused
child keeps its resources. `kill` still works, and `reap` releases finished
jobs. Use a percent sign for the pipeline IDs from `jobs` in these controls,
for example `pause %1`. The pipeline-only commands `fg` and `cancel` take a bare ID.

These interactive additions ship in the normal shell. The diagnostic
validation shell retains its existing foreground-only command set.

## C2 command execution acceptance checklist

The C2 command-execution sentence requires the following behaviors. The scope is
the documented ASCII/80-byte shell, kernel-owned root/cwd and immutable installed
APP namespace. `NAME PATH` and `run NAME PATH` use arbitrary installed names, not
a kernel or shell program whitelist. Names are 1–16 ASCII letters, digits, `_`
or `-`, compared case-insensitively by the kernel. Built-ins retain precedence
and their invalid syntax never falls through to external execution. Each launch
passes exactly one path argument; Tab still completes only built-ins.

- [x] **`cd`:** validated directory-handle adoption, default `/`, failed changes
  preserve cwd. Evidence: `parser::tests::directory_commands_preserve_paths_for_kernel_resolution`,
  `run_directory_scope_probe` in `kernel/src/userspace.rs`, and `cd`/`pwd`
  steps in `tools/xtask/src/normal_boot.rs`.
- [x] **`pwd`:** reports kernel-owned cwd, including after navigation and fresh
  shell replacement. Evidence: the same real-manager probe (including short and
  unmapped copy-out rejection) and normal transcript session-reset steps.
- [x] **Relative paths:** read/write/append/stat/list/create/remove resolve from
  cwd, children inherit its scope, removed cwd fails. Evidence: `path_policy`
  host tests, `run_directory_scope_probe` and normal directory/native steps.
- [x] **Quoting:** single/double quotes, adjacent fragments and empty words;
  unterminated quotes reject before mutation. Evidence:
  `parser::tests::quotes_and_escapes_decode_before_command_classification`,
  `malformed_words_fail_before_dispatch_and_leave_no_parser_state` and the
  normal transcript's quoted write/read-back and rejected replacement.
- [x] **Escaping:** escaped bytes preserve argument boundaries, trailing escapes
  reject. Evidence: those parser tests, exact/exceeded line and word-budget
  regressions, and visible escaped-space/trailing-backslash transcript steps.
- [x] **General named launch:** direct arbitrary installed names and explicit
  `run NAME PATH`. Production dispatch and the retained fixture now include
  `C2-NAMED.APP`, a WC ELF installed under a name absent from shell verbs.
  Evidence: parser raw-name/arity tests, kernel name/bounds tests and clean
  normal debug/release steps for mixed-case quoted name, relative argument,
  invalid ELF/ABI/missing name, job exhaustion, five failed spawns (more than
  the executable-handle capacity), subsequent success and exact frame recovery.
- [x] **Exit-status reporting:** `wait` exposes success (0), I/O failure (2) and
  killed (137), rejects live/reaped jobs and reclaims slots. Evidence: normal
  job/native transcript steps and `stored_program_probe` failed-reap-copyout,
  kill/reap/stale-control checks. `ps` also renders terminated codes; no `$?`
  or built-in status variable is promised.
- [x] **Directory confinement below the shell:** root/cwd are kernel-owned;
  adopting cwd requires a live owned READ directory capability. Evidence:
  `path_policy` tests with a narrower `/USER` root, prefix-confusion and traversal
  failures; real-manager forged/stale/wrong-kind/wrong-rights handle tests,
  child inheritance and full cleanup.
- [x] **Text normalization is not authority:** quoted `..` reaches the kernel
  unchanged; traversal checks each existing directory and rejects root escapes
  even followed by re-entry. Evidence:
  `parser::tests::quoted_parent_components_reach_the_authority_layer_unchanged`,
  real-VFS `path_policy` regressions and normal quoted/root/intermediate-path
  rejection steps with unchanged cwd/file contents.

The historical C2 partial note also listed mutable-storage executable loading and
executable search paths. Those broader loading/discovery capabilities remain open;
the original C2 sentence does not require them. Installed-name lookup uses the
single immutable boot container regardless of cwd, never a writable file shadowing
a built-in or installed image. The broader [C1 application contract](STORED_PROGRAMS.md)
still lacks mutable ELF loading, multi-argument/environment/stdio integration and
caller-selected budgets. This checklist does not close that gate or all of C2.
The direct-name syntax changes no ABI or storage format. Rebuilding the previous
shell restores explicit `run NAME PATH` behavior; stored images need no migration.

### October 19 merged-source acceptance

The [merged-source full suite and skeptical criterion audit](VERIFICATION.md#october-19-acadae-merged-acceptance-and-roadmap-audit)
pass on clean `7126668`. Current retained normal debug/release transcripts are
`build/normal-evidence/1792414587044875000/normal-debug/` and
`build/normal-evidence/1792414649221269000/release/`; the full memory proof is
`build/validation-evidence/1792414109889027000/serial-memory/`.
Every checklist criterion above has passing retained tests. The older branch
index and cited normal transcripts are absent in this checkout; paths below
are historical reports. The merged record supplies fresh local evidence.

### October 19 historical branch close-out report

Clean committed implementation `cf141aaa85a6e63bbef568c1f8605f594188dcbd`
passed `cargo xtask test-release` (both normal debug and release images),
`cargo xtask test-memory` and `cargo xtask test-serial` on the matching
`genos-q35-tcg-v4` environment (Rust 1.97.0, QEMU 11.1.2 and the pinned firmware).
All host suites passed in the aggregate attempts: 470 kernel library tests,
37 shell tests, 67 xtask tests and the ABI suites. Formatting, strict Clippy for
the changed targets, documentation links and dependency-direction checks pass.
Temporary directories were kept under this worktree with
`TMPDIR="$PWD/build/c2-tmp"`; no remote check is claimed.

Retained local proof:

| Gate | Artifact |
| --- | --- |
| Clean normal debug | `build/normal-evidence/1792411539328171000/normal-debug/{manifest.txt,serial.log}` |
| Clean normal release | `build/normal-evidence/1792411607422741000/release/{manifest.txt,serial.log}` |
| Ten physical allocation cutoffs for each utility; ownership/exhaustion/cleanup | `build/validation-evidence/1792411833599647000/serial-memory/` |
| Narrow serial round trip (24,881 ms) | `build/validation-evidence/1792411345554328000/serial-input/` |
| Starting-source `22fcdc1` serial control (28,643 ms) | `build/validation-evidence/1792411892161042000/serial-input/` |
| Aggregate test output, including successful host/storage/main-network gates | `build/c2-close-full-test.log` |
| Artifact index with source/profile identities and hashes | `build/c2-close-evidence-index.json` |

The complete `cargo xtask test` **did not pass** in this environment. Three clean
attempts exceeded the unchanged 30,000 ms serial-input deadline; one completed
its nonce exchange but lacked time for the required settling interval. The final
attempt passed that gate in 27,820 ms, then exceeded the unchanged 30,000 ms
`network-without-http` deadline before the input challenge. Its serial tail
shows the existing boot-time init lifecycle probe; the generic command dispatcher
had not processed an interactive command. These results are consistent with the
[starting revision's recorded timing failures](VERIFICATION.md#october-19-post-batch-serial-timeout-investigation),
the unchanged-code narrow pass and the starting-source control near the same
deadline. This evidence points to host timing variability as the environmental
limitation; no test,
marker, settling interval or deadline was weakened. Later aggregate SDK/CPU/
recovery phases were not reached, and no aggregate green result is claimed.
The assigned behavior checklist closes using its passing narrow evidence under
the task's environmental-failure exception.

Failure evidence remains at `build/validation-evidence/1792411296326479000/serial-input/`,
`1792411492952605000/serial-input/`, `1792411765266847000/serial-input/` and
`1792412237022603000/network-without-http/`, with earlier outputs in
`build/c2-close-full-timeout*.log`. The initial `b053d80` full attempt failed the
validation shell's eight-page link budget (output:
`build/c2-close-full-initial-failed.log`); `cf141aa` shares dispatch and delegates
name validation to the existing kernel boundary. The actual validation link now
uses 32,742/32,768 executable bytes (26 spare), with the original limit retained.

The optional lexical unsafe inventory check already fails on starting source
`22fcdc1` because its shared baseline predates other merged changes. Comparing
generated inventories of that source and this implementation shows identical
unsafe sites/counts; no baseline was replaced. The control and comparison are
retained as `build/c2-baseline-unsafe-check.log` and
`build/c2-{baseline,current}-unsafe.json`.

The full-test output SHA-256 is
`bd38953765913c4bf3a8cb3f97b60a78cf8de417a3fd764878d6478373f9a8fe`;
the evidence-index SHA-256 is
`1d9d0faa63a45606d36d2495bc264c528ee32505f42fa415eb8733fba5a40d20`.

## Directory command local evidence (historical C2 partial)

`cargo xtask test` passed on clean source `d33488c` with the pinned QEMU 11.1.2
reference environment. The retained aggregate log is
`build/c2-full-test-retry-current.log`. Normal debug and release runs retain
serial logs/manifests below `build/normal-evidence/1792362919271907000/` and
`build/normal-evidence/1792362970628706000/`; each manifest records the tested
commit, clean tree, image identities and reference environment. The earlier
`build/c2-full-test-current.log` retains a failed ABI-banner fixture run; that
fixture was corrected before the passing full run.

The host suite passed 313 kernel library tests, 15 shell library tests and 46
xtask tests, plus the ABI tests. Directory-policy tests include a narrower
`/USER` root, prefix confusion, missing/file intermediate traversal and exact
path exhaustion. The lifecycle gate exercises forged/stale/wrong-kind/insufficient
rights handles, undersized/unmapped copy-out, file-handle exhaustion after cwd
adoption, forged navigation completions, child scope inheritance and teardown.
The normal transcripts exercise real `cd`/`pwd`, relative read/write/append/stat/
list/create/remove, escape rejection without mutation, temporary-handle cleanup,
a removed cwd, recovery through absolute `cd`, and fresh cwd after session restart.
The retained quoting and child-status tests also pass. On that historical source,
general named executable launch remained open; the current close-out evidence
and scoped checklist are above.


## Bounded file commands (C2)

`cp SOURCE TARGET` copies a complete bounded file; `mv SOURCE TARGET` atomically
renames/replaces a file. `edit PATH LINE TEXT`, `addline PATH TEXT` and
`delline PATH LINE` save one line operation per command; quote `""` for an empty
replacement or appended line. Line editing works on printable ASCII/LF
files in `/USER` with one-based lines. Both input and edited result must fit 8 KiB. Use `cp` to copy between volumes and
`mv` to rename within one volume. A copy to `/USER` over 1 MiB or beyond the remaining pool fails
before changing the destination. A successful persistent change uses one
storage commit. Session changes stay in memory. Copy reads stored VFS bytes: copying `/MEMORY.STATUS` gives the boot
report, while `mem`/`cat` request fresh per-open diagnostics. Existing `cat`
rendering omits blank records and wraps long ones; line editing counts actual
file lines. See [contracts and criterion evidence](FILE_TOOLS.md).

`dns [--aaaa] NAME [SERVER_IPV4 PORT]` requests A by default or AAAA
with `--aaaa`. Both use UDP over IPv4. An AAAA reply does not provide
an IPv6 application socket. Without an explicit endpoint the command uses
DHCP's resolver on port 53.
`ping IPV4` sends bounded real ICMPv4 echo and reports reply/no reply. Both
close their sockets on success and failure and return to the prompt without a
NIC. DNS has no CNAME following, TCP fallback or authentication; ping provides
no RTT statistics. See the [bounded protocol contract](adr/0020-bounded-console-network-diagnostics.md)
and [file-tool acceptance evidence](FILE_TOOLS.md). ABI call 0 remains a
constant-reply test and sends no network packet.
