# Bounded shell scripts (C3)

The active Ring 3 shell runs `source PATH` in both normal/release and validation
images. It also runs optional `/USER/STARTUP.SH` once per shell launch, after
validation probes (when enabled) and before its readiness banner. The same
`userspace/shell/src/script.rs` engine runs in the retained host tests.

## Execution contract

`run(host, source)` parses the whole source before invoking any command. It
executes sequential lines, local variables, status conditionals and counted
loops. `run_file(host, path, optional)` copies bounded source bytes into an
invocation-local snapshot and attempts to close its handle before parsing or executing. `run_startup(host)`
uses `/USER/STARTUP.SH` with optional-file policy. Only a distinct `Missing`
open result is ignored; permission/storage/open, read, close, syntax and runtime
errors are returned. The shell displays source path, line and error message,
then returns to input.
Startup failure still reaches the readiness banner and usable commands. A
nonzero command status is diagnosed and can select an `else` branch; interactive
`source` reports the final `script status=N`. This does not add an interactive
status variable. Source bytes stay unchanged during parsing/execution; loading
does not promise an atomic filesystem version if another process writes the file.

A `Host` supplies bounded open/read/close operations, command execution returning
an actual unsigned status, and a failed-command diagnostic callback. Every
successful open receives exactly one close attempt, including short-read,
overlength, invalid-count and read-error paths. A close error prevents execution;
a read error takes precedence if both read and close fail. A backend must define
whether a failed close retires its handle. The component owns no process, VFS
node, stream or persistent mutation. It cannot roll back effects of commands
that completed before a runtime error.

Command classification forwards the existing parser's `echo`, `cat`, `touch`,
`write`, `append`, `pwd` and `cd` variants to the host. The shell adapter
executes their real VFS, console and working-directory
syscalls using its existing capabilities. Reads/cwd copy-out stage through the
mapped ABI data page before copying into interpreter storage. Command statuses
include read/write/close and console failures. The loader closes the source
handle before any command can acquire another file handle.
`true` and `false` execute inside the engine and return 0 and 1 respectively.
Other commands, recursive sourcing, process launch and session exit fail parsing.

The initial status is zero. A command replaces it; `set`, comments and control
lines preserve it. Nonzero host command results call `failed_command` with the
one-based source line and continue, so the following `if` can handle failure.
`false` deliberately returns 1 without a diagnostic. The final command status
is returned on completion. Interpreter errors stop immediately with an `Error`
containing a kind, one-based line and actionable message; line zero identifies
a load error before source lines are available. The shell prints the source
path alongside errors, including failed commands.

## Executed grammar

One instruction occupies one line; blank lines and lines whose first non-space
byte is `#` are ignored. LF and CRLF are accepted. Inline comments and command
separators have no special interpretation. Printable ASCII words use the existing
shell parser's single/double quotes and backslash escapes.

```text
# Example source file (LF or CRLF).
set RESULT 'file available'
cat /USER/INPUT.TXT
if
    echo ${RESULT}
else
    echo 'input unavailable'
end
repeat 3
    echo 'one iteration'
end
```

- `set NAME VALUE` assigns or replaces one local variable. Names are 1–16 ASCII
  letters/digits/underscores and start with a letter or underscore. Quote values
  containing spaces; an empty quoted value is allowed. Variables are fresh for
  every invocation, including startup. Only effects implemented by the host can
  survive invocation completion.
- `${NAME}` substitutes a **whole decoded argument** after quote decoding,
  including single-quoted arguments. It never substitutes the command verb.
  `x${NAME}` stays literal. Undefined variables fail only if their line executes.
  Expanded bytes remain one argument: spaces, quotes, slashes and command-like
  text cannot introduce another argument or instruction. Script arguments are
  joined with one space after decoding/substitution; repeated spacing inside a
  quoted argument remains intact. This differs from interactive `echo`'s
  preservation of plain separators.
- `if` tests the preceding command status: zero enters its body, nonzero enters
  optional `else`. `end` closes either a conditional or a repeat block. A second
  `else`, an `else` on a repeat, a stray `end` or an unclosed block is an error.
- `repeat N` executes its body exactly N times, with a literal decimal count
  from 0 through 16. Zero skips the body. Inner counts reset on each outer
  iteration. Syntax is checked even in skipped bodies; variable lookup occurs
  only during execution.

These controls execute in the guest and in the retained host tests. Pipeline,
redirection, arithmetic, command substitution, expression tests, user functions
and variable persistence are absent.

## Resource limits and evidence

| Resource | Limit and failure |
| --- | --- |
| Source | 512 bytes; loading rejects overflow rather than executing a prefix |
| Physical lines | 64; a final LF does not add a phantom line |
| Source / expanded command | 80 bytes, at most 16 decoded words |
| Variables | 8 live names, 16-byte names, 64-byte values; replacement uses the same slot |
| Nested blocks | 4 conditionals/repeats combined |
| Count per repeat | 0–16 |
| Work per invocation | 256 visited lines, including comments/control/blank lines; skipped ranges cost no visits |
| Source read request | At most 128 bytes; short reads continue and a final EOF probe is required |

The production engine uses fixed stack arrays and no heap allocation or recursive
execution. Its work limit bounds interpreter visits, not the latency of an
arbitrary host callback; the backend must independently bound syscalls, output
and I/O. Read callbacks must return EOF, an error, or positive bounded progress.
Variables, parse tables and loop state are invocation-local and are discarded
on completion or error.

## Startup configuration and failure policy

The shell begins at `/`. Startup `cd` changes the session's cwd, and startup
file writes use the same acknowledged storage rules as interactive commands.
Variables and status remain local to that invocation. Configuration is explicit
script execution; there is no additional key/value file or persistent environment.
A replacement shell begins fresh and reruns startup, so configuration commands
should tolerate repetition. Startup is bounded to 256 interpreter visits and
cannot recursively source files or exit the session.

The ABI's open error does not distinguish a missing file from resource exhaustion.
The adapter therefore first opens `/USER`, enumerates at most 65 entries with
validated copy-out sizes/names, and closes the directory. A successful scan
without a case-insensitive `STARTUP.SH` match is the only ignored absence.
Directory open/read/close failures are reported; an existing unreadable file or
directory named `STARTUP.SH` is an error. A found file is opened with READ only.
Other `source` open failures are reported, including absent paths. No default
startup file is installed. Use an editor/host storage fixture to create multiline
source: interactive backslash escapes do not translate `\n` into a newline.

A command error can leave earlier successful effects in place. Syntax is checked
across the entire source before effects; runtime variable/work-limit errors stop
at the failing line. The shell keeps running after either kind. `cat`/append
EOF scans are bounded to 65 reads, covering the current 512-byte VFS file limit.
No cancellation of scheduler-blocked jobs is promised by this sequential language.

## Acceptance checklist and retained evidence

This checklist enumerates the complete C3 scripting item, independently of C3's
pipeline/job items. **Implemented, local evidence:** all ten normal/validation
cases passed at clean merged `6be6680fbde26b2ebea9d571184d9b2738dbb189` on profile
`genos-q35-tcg-v4`, Rust 1.97.0, QEMU 11.1.2 and the pinned firmware.
Retained merged-source campaign:
`build/scripting-evidence/1792431717037939000/`; each
`{normal,validation}/{session,startup,syntax,unreadable,startup-runtime}/`
contains `manifest.json`, `serial.log`, `fixtures.json` and the QEMU command.
The complete suite output is `build/al-am-an-qualification/full-test.log`;
see the [merged acceptance and skeptical audit](VERIFICATION.md#october-19-alaman-merged-acceptance-and-roadmap-audit).

- [x] **Small documented scripting language:** the grammar above is implemented
  by `script::run`; `sequential_comments_quotes_variables_and_crlf_execute`,
  `status_branches_repeat_zero_and_nested_blocks_have_execution_semantics` and
  `expansions_are_data_and_preserve_path_and_text_argument_boundaries` retain
  host semantics. `tools/test_scripting.py` session fixtures exercise the same
  engine with actual Ring 3 echo/cat/touch/write/append/pwd/cd, local variables,
  status branches, comments and counted loops.
- [x] **Startup/configuration handling:** `run_startup`, its host-file test
  `actual_host_files_execute_and_startup_failure_allows_a_fresh_invocation`,
  and guest `session` (absent startup), `startup` (lowercase filename, cwd and
  subsequent relative file use), `syntax`, `unreadable` and `startup-runtime`
  fixtures cover the policies above. Both boot policies use the production startup adapter.
- [x] **Actionable errors:** host parse/load/runtime tests retain line/kind
  assertions. Guest syntax, undefined-variable, line/work-exhaustion, nonexistent
  path, directory-read and failed-command cases require exact path/line/message
  records, handled nonzero command status and a subsequent nonce echo/pwd.
- [x] **Advertise syntax only with execution semantics:** interactive parser
  test `source_requires_one_path_and_never_falls_through_to_launch` admits
  exactly one source path; `recursive_source_and_session_exit_are_rejected_before_effects`
  and existing all-source admission tests reject unsupported execution before
  commands run. The grammar documents literal argument substitution, actual
  status/loop behavior and absent pipeline/redirection/eval features explicitly.

Additional cleanup/exhaustion evidence: fifteen retained `script::tests` cover
exact/exceeded byte/line/word/name/value/depth/iteration/work limits, every selected
partial-read failure, invalid read counts, open/close failures and 100 repeated
loads with balanced handle ownership. Guest session fixtures execute twelve
successful loads plus failure/recovery loads with only four file handles,
require unchanged frame accounting and admit exactly 512 source bytes. A 513-byte
guest VFS file is unavailable under the existing 512-byte file limit; source
overflow remains covered by the host loader test. Seven harness tests reject
omitted/duplicate/reordered/forged responses, wrong nonces/policies, memory leaks,
faults and effects before full-source admission; an early VM setup error also
removes the disposable data image.

Reproduce host evidence with `cargo test --offline -p genos-shell --lib` and
`python3 -m unittest discover -s tools -p test_scripting_harness.py`. Commit first,
then run `cargo xtask test-scripting` (also included in `cargo xtask test`). The
QEMU gate retains per-mode/case `serial.log`, fixture sources, command and manifest
with exact source commit, environment identity, image/shell/fixture/log hashes,
frame baseline and pass/fail result under `build/scripting-evidence/`. Disposable
data images are deleted after each case. No remote CI result is claimed.

The merged `6be6680` shell layouts are 18,728 RX / 1,776 RW bytes (normal) and
29,784 RX / 1,776 RW bytes (validation), recorded in each case manifest.
The full-system gate passed on that same clean source; its retained output and
manifest index are linked in the merged acceptance record above.

## Build placement, compatibility and rollback

`cargo xtask build`, `build-test` and `build-release` scope PIC, the target core's
kernel code model, fat LTO and `-no-pie` to the shell build/dependencies. The final
shell remains a statically resolved, fixed-address **ET_EXEC**, with no runtime
relocations, interpreter or dynamic loader. PIC gives nearby text/data relative
references; using core's code model permits cross-crate LTO. The kernel keeps its
large static code model. This is a pinned-compiler packaging choice: the kernel
code model normally targets negative addresses, while this shell uses a high
positive address; PIC references and static resolution are checked for this
compiler/profile, not claimed for arbitrary toolchains.
`tools/test_scripting.py::elf_layout` rejects other ELF
types, extra/dynamic segments, relocation sections and violations of the
32,768-byte RX / 4,096-byte RW budgets in both images. The combined C1/C2/C3
shell places constants in one additional R/NX page at `0x400000001000`, an
already admitted image slot; its 4,096-byte limit, exact segment addresses and
permissions are checked too. The stack guard and executable/writable limits
remain unchanged. The shell uses one more mapped image page than the earlier
two-segment build. No probe or budget was
removed. The shell omits frame pointers (it has no unwinder); kernel frame pointers
remain enabled. Use xtask for linked images; direct shell build without these flags can
exceed the validation text ceiling. The full system gate checks existing probes
against this packaging change. `USER_DIRECTORY_READ_OK` remains scoped to the
original successful root-entry/cursor-zero probe; startup directory enumeration
retains per-operation diagnostics and cannot duplicate that boot proof.

The scripting integration changes no ABI or storage format. Rollback removes the
shell command/startup adapter and its build flags while retaining existing user
files; a `STARTUP.SH` then becomes inert data. Moving the engine to the old build
flags without disabling integration can exceed the RX ceiling.
