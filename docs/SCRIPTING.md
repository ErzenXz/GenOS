# Bounded scripting component (C3 partial)

`userspace/shell/src/script.rs` implements a host-tested language engine and
file-loading policy, exported by the shell library's opt-in `scripting` feature
(and enabled in its host unit tests). Neither boot policy enables it.
It is **not connected to the active Ring 3 shell**: there
is no interactive `source` command or automatic guest startup file execution.
The grammar below describes the executable component API, not additional
interactive shell syntax. C3's scripting criterion remains unchecked.

## Execution contract

`run(host, source)` parses the whole source before invoking any command. It
executes sequential lines, local variables, status conditionals and counted
loops. `run_file(host, path, optional)` loads an immutable source snapshot and
attempts to close its handle before parsing or executing. `run_startup(host)`
uses `/USER/STARTUP.SH` with optional-file policy. Only a distinct `Missing`
open result is ignored; permission/storage/open, read, close, syntax and runtime
errors are returned. The caller decides how to display errors and resume its
session. Startup failure cannot terminate a session through these APIs.

A `Host` supplies bounded open/read/close operations, command execution returning
an actual unsigned status, and a failed-command diagnostic callback. Every
successful open receives exactly one close attempt, including short-read,
overlength, invalid-count and read-error paths. A close error prevents execution;
a read error takes precedence if both read and close fail. A backend must define
whether a failed close retires its handle. The component owns no process, VFS
node, stream or persistent mutation. It cannot roll back effects of commands
that completed before a runtime error.

Command classification forwards the existing parser's `echo`, `cat`, `touch`,
`write`, `append`, `pwd` and `cd` variants to the host. Their filesystem,
console and working-directory behavior must be supplied by that adapter;
this component does not grant authority or implement a guest syscall backend.
`true` and `false` execute inside the engine and return 0 and 1 respectively.
Other commands, recursive sourcing, process launch and session exit fail parsing.

The initial status is zero. A command replaces it; `set`, comments and control
lines preserve it. Nonzero host command results call `failed_command` with the
one-based source line and continue, so the following `if` can handle failure.
`false` deliberately returns 1 without a diagnostic. The final command status
is returned on completion. Interpreter errors stop immediately with an `Error`
containing a kind, one-based line and actionable message; line zero identifies
a load error before source lines are available. Displaying the source path
alongside that result remains the session adapter's responsibility.

## Component grammar

One instruction occupies one line; blank lines and lines whose first non-space
byte is `#` are ignored. LF and CRLF are accepted. Inline comments and command
separators have no special interpretation. Printable ASCII words use the existing
shell parser's single/double quotes and backslash escapes.

```text
# Example component source; host supplies cat/write/echo semantics.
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

These controls are engine operations with retained execution tests. Pipeline,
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

`cargo test --offline -p genos-shell --lib script` passes fourteen retained tests.
They execute branch/loop/status semantics, expansion without argument injection,
parse rejection before any effects, command failure diagnostics, undefined
variables, exact and exceeded byte/line/word/name/value/depth/iteration/work
limits, every selected partial-read failure, invalid read counts, close/open
errors and 100 repeated loads with balanced handle ownership. A real host-file
fixture covers absent/successful/malformed startup files and subsequent script
execution with source handles retired. This is host filesystem evidence, not
GenOS storage, syscall, prompt-return or durability qualification. Local output
is retained in `build/c3-targeted-tests.log`.

## Remaining integration

The active shell needs a status-returning command adapter, safe syscall copy-out
staging in its mapped ABI data page, source-path/line diagnostic display,
configuration invocation and real guest transcripts for success, failure,
exhaustion and subsequent prompt recovery. Startup must define session-visible
configuration state and missing/inaccessible-file policy at the actual ABI.

An integration experiment exceeded the validation shell's existing eight-page
RX budget (42,760 bytes for a 32,768-byte ceiling); the normal image fit. No
budget was raised and no validation probes were removed. The attempted wiring
and compiler experiments are not shipped. Code placement/size must be resolved
before enabling this engine in both boot policies. The current component does
not change the ABI or storage format; reverting its module/export and parser
helpers needs no data migration.
