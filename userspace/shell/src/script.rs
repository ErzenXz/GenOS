//! Fixed-resource, line-oriented scripts. No allocation, recursive source or eval.

use crate::parser::{Command, ParsedLine};

pub const SOURCE_MAX: usize = 512;
pub const LINE_MAX: usize = 64;
pub const DEPTH_MAX: usize = 4;
pub const VARIABLE_MAX: usize = 8;
pub const VALUE_MAX: usize = 64;
pub const ITERATION_MAX: u8 = 16;
pub const STEP_MAX: usize = 256;
pub const STARTUP_PATH: &[u8] = b"/USER/STARTUP.SH";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    Missing,
    Open,
    Read,
    Close,
    SourceLimit,
    Parse,
    Block,
    DepthLimit,
    LineLimit,
    Variable,
    Expansion,
    StepLimit,
    Command,
}

impl ErrorKind {
    pub const fn message(self) -> &'static [u8] {
        match self {
            Self::Missing => b"script not found; check path",
            Self::Open => b"cannot open script; check path and storage",
            Self::Read => b"cannot read script; check file type/storage",
            Self::Close => b"script close failed",
            Self::SourceLimit => b"script exceeds 512 bytes",
            Self::Parse => b"invalid syntax/command; see docs/SCRIPTING.md",
            Self::Block => b"unmatched/duplicate else/end or missing end",
            Self::DepthLimit => b"block nesting exceeds 4",
            Self::LineLimit => b"script exceeds 64 lines",
            Self::Variable => b"invalid variable or variable/value limit (8/64)",
            Self::Expansion => b"undefined variable or expanded line exceeds 80 bytes",
            Self::StepLimit => b"execution exceeds 256 steps; reduce loops",
            Self::Command => b"command failed; check arguments/storage/rights",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Error {
    /// Zero denotes a file-loading error, before a source line was available.
    pub line: usize,
    pub kind: ErrorKind,
}

/// Reads must make bounded progress or return EOF/error. The runtime
/// adapter must stage syscall copy-outs in its mapped ABI data buffer. Every successful
/// open gets exactly one close attempt, including failed reads and exhaustion.
pub trait Host {
    fn open(&mut self, path: &[u8]) -> Result<u64, ErrorKind>;
    fn read(&mut self, handle: u64, bytes: &mut [u8]) -> Result<usize, ErrorKind>;
    fn close(&mut self, handle: u64) -> Result<(), ErrorKind>;
    fn command(&mut self, command: Command<'_>) -> u8;
    fn failed_command(&mut self, line: usize);
}

/// Configuration-file policy used by the session adapter. Variables are local
/// to this invocation; only effects implemented by the host survive it.
pub fn run_startup(host: &mut impl Host) -> Result<u8, Error> {
    run_file(host, STARTUP_PATH, true)
}

/// Missing optional startup files are skipped. Other load/parse/runtime errors
/// return to the caller. The host owns command effects and session recovery.
pub fn run_file(host: &mut impl Host, path: &[u8], optional: bool) -> Result<u8, Error> {
    let handle = match host.open(path) {
        Ok(handle) => handle,
        Err(ErrorKind::Missing) if optional => return Ok(0),
        Err(kind) => return Err(Error { line: 0, kind }),
    };
    let mut source = [0; SOURCE_MAX];
    let mut length = 0;
    let loaded = loop {
        let mut chunk = [0; 128];
        match host.read(handle, &mut chunk) {
            Ok(0) => break Ok(()),
            Ok(count) if count <= chunk.len() && count <= SOURCE_MAX - length => {
                source[length..length + count].copy_from_slice(&chunk[..count]);
                length += count;
            }
            Ok(count) if count > chunk.len() => break Err(ErrorKind::Read),
            Ok(_) => break Err(ErrorKind::SourceLimit),
            Err(kind) => break Err(kind),
        }
    };
    let closed = host.close(handle);
    loaded.and(closed).map_err(|kind| Error { line: 0, kind })?;
    run(host, &source[..length])
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Empty,
    Command,
    Set,
    If,
    Else,
    Repeat(u8),
    End,
}

#[derive(Clone, Copy, Debug)]
struct Line {
    start: usize,
    end: usize,
    kind: Kind,
    jump: usize,
}

const EMPTY: Line = Line {
    start: 0,
    end: 0,
    kind: Kind::Empty,
    jump: 0,
};

fn identifier(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= 16
        && (name[0].is_ascii_alphabetic() || name[0] == b'_')
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

fn classify(parsed: &ParsedLine) -> Result<Kind, ErrorKind> {
    if parsed.count() == 0 {
        return Ok(Kind::Empty);
    }
    let count = parsed.count();
    match parsed.script_word(0) {
        b"set" if count == 3 && identifier(parsed.script_word(1)) => Ok(Kind::Set),
        b"if" if count == 1 => Ok(Kind::If),
        b"else" if count == 1 => Ok(Kind::Else),
        b"end" if count == 1 => Ok(Kind::End),
        b"repeat" if count == 2 => {
            let mut value = 0u8;
            let word = parsed.script_word(1);
            if word.is_empty() || word.len() > 2 {
                return Err(ErrorKind::Parse);
            }
            for byte in word {
                if !byte.is_ascii_digit() {
                    return Err(ErrorKind::Parse);
                }
                value = value
                    .checked_mul(10)
                    .and_then(|v| v.checked_add(byte - b'0'))
                    .ok_or(ErrorKind::Parse)?;
            }
            if value > ITERATION_MAX {
                return Err(ErrorKind::Parse);
            }
            Ok(Kind::Repeat(value))
        }
        b"true" | b"false" if count == 1 => Ok(Kind::Command),
        _ => match parsed.command() {
            Command::Echo(_)
            | Command::Cat(_)
            | Command::Touch(_)
            | Command::Cd(_)
            | Command::Pwd
            | Command::Write { .. } => Ok(Kind::Command),
            _ => Err(ErrorKind::Parse),
        },
    }
}

/// Parse every branch before effects, then execute with fresh variables/status.
/// `if` tests the preceding command status (zero is success). Nonzero commands
/// continue, with a line diagnostic; interpreter errors stop the current script.
pub fn run(host: &mut impl Host, source: &[u8]) -> Result<u8, Error> {
    if source.len() > SOURCE_MAX {
        return Err(Error {
            line: 0,
            kind: ErrorKind::SourceLimit,
        });
    }
    let mut lines = [EMPTY; LINE_MAX];
    let mut count = 0;
    let mut offset = 0;
    let mut blocks = [0; DEPTH_MAX];
    let mut depth = 0;
    for raw in source.split_inclusive(|byte| *byte == b'\n') {
        let number = count + 1;
        let fail = |kind| Error { line: number, kind };
        if count == LINE_MAX {
            return Err(fail(ErrorKind::LineLimit));
        }
        let text = raw.strip_suffix(b"\n").unwrap_or(raw);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        let kind = if text.iter().all(|byte| *byte == b' ')
            || text.iter().find(|byte| **byte != b' ') == Some(&b'#')
        {
            // Comments still obey the line and ASCII budgets.
            if text.len() > 80 || text.iter().any(|b| !(b' '..=b'~').contains(b)) {
                return Err(fail(ErrorKind::Parse));
            }
            Kind::Empty
        } else {
            let parsed = ParsedLine::new(text).map_err(|_| fail(ErrorKind::Parse))?;
            classify(&parsed).map_err(fail)?
        };
        lines[count] = Line {
            start: offset,
            end: offset + text.len(),
            kind,
            jump: 0,
        };
        match kind {
            Kind::If | Kind::Repeat(_) => {
                if depth == DEPTH_MAX {
                    return Err(fail(ErrorKind::DepthLimit));
                }
                blocks[depth] = count;
                depth += 1;
            }
            Kind::Else => {
                if depth == 0 || !matches!(lines[blocks[depth - 1]].kind, Kind::If) {
                    return Err(fail(ErrorKind::Block));
                }
                lines[blocks[depth - 1]].jump = count + 1;
                blocks[depth - 1] = count;
            }
            Kind::End => {
                if depth == 0 {
                    return Err(fail(ErrorKind::Block));
                }
                depth -= 1;
                let start = blocks[depth];
                lines[start].jump = count + 1;
                lines[count].jump = start;
            }
            _ => {}
        }
        count += 1;
        offset += raw.len();
    }
    if depth != 0 {
        return Err(Error {
            line: blocks[depth - 1] + 1,
            kind: ErrorKind::Block,
        });
    }

    let mut variables = [Variable::EMPTY; VARIABLE_MAX];
    let mut remaining = [0; LINE_MAX];
    let mut status = 0;
    let mut pc = 0;
    let mut steps = 0;
    while pc < count {
        let line = lines[pc];
        let fail = |kind| Error { line: pc + 1, kind };
        if steps == STEP_MAX {
            return Err(fail(ErrorKind::StepLimit));
        }
        steps += 1;
        match line.kind {
            Kind::If if status != 0 => {
                pc = line.jump;
                continue;
            }
            Kind::Else => {
                pc = line.jump;
                continue;
            }
            Kind::Repeat(0) => {
                pc = line.jump;
                continue;
            }
            Kind::Repeat(times) => remaining[pc] = times,
            Kind::End => {
                let start = line.jump;
                if matches!(lines[start].kind, Kind::Repeat(_)) {
                    remaining[start] -= 1;
                    if remaining[start] != 0 {
                        pc = start + 1;
                        continue;
                    }
                }
            }
            Kind::Set | Kind::Command => {
                let parsed = ParsedLine::new(&source[line.start..line.end])
                    .map_err(|_| fail(ErrorKind::Parse))?;
                let expanded = parsed
                    .substitute(|name| {
                        variables
                            .iter()
                            .find(|var| var.name() == name && !name.is_empty())
                            .map(Variable::value)
                            .ok_or(())
                    })
                    .map_err(|_| fail(ErrorKind::Expansion))?;
                if matches!(line.kind, Kind::Set) {
                    let name = expanded.script_word(1);
                    let value = expanded.script_word(2);
                    if value.len() > VALUE_MAX {
                        return Err(fail(ErrorKind::Variable));
                    }
                    let index = variables
                        .iter()
                        .position(|var| var.name() == name)
                        .or_else(|| variables.iter().position(|var| var.name_len == 0))
                        .ok_or_else(|| fail(ErrorKind::Variable))?;
                    variables[index] = Variable::new(name, value);
                } else {
                    status = match expanded.script_word(0) {
                        b"true" => 0,
                        b"false" => 1,
                        _ => host.command(expanded.command()),
                    };
                    if status != 0 && expanded.script_word(0) != b"false" {
                        host.failed_command(pc + 1);
                    }
                }
            }
            _ => {}
        }
        pc += 1;
    }
    Ok(status)
}

#[derive(Clone, Copy)]
struct Variable {
    name: [u8; 16],
    name_len: usize,
    value: [u8; VALUE_MAX],
    value_len: usize,
}
impl Variable {
    const EMPTY: Self = Self {
        name: [0; 16],
        name_len: 0,
        value: [0; VALUE_MAX],
        value_len: 0,
    };
    fn new(name: &[u8], value: &[u8]) -> Self {
        let mut var = Self::EMPTY;
        var.name[..name.len()].copy_from_slice(name);
        var.name_len = name.len();
        var.value[..value.len()].copy_from_slice(value);
        var.value_len = value.len();
        var
    }
    fn name(&self) -> &[u8] {
        &self.name[..self.name_len]
    }
    fn value(&self) -> &[u8] {
        &self.value[..self.value_len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{vec, vec::Vec};

    #[derive(Default)]
    struct TestHost {
        source: Vec<u8>,
        offset: usize,
        opens: usize,
        closes: usize,
        live: bool,
        reads: usize,
        fail_read: Option<usize>,
        fail_open: bool,
        missing: bool,
        fail_close: bool,
        invalid_count: bool,
        output: Vec<Vec<u8>>,
        failures: Vec<usize>,
    }
    impl Host for TestHost {
        fn open(&mut self, _: &[u8]) -> Result<u64, ErrorKind> {
            if self.missing {
                return Err(ErrorKind::Missing);
            }
            if self.fail_open {
                return Err(ErrorKind::Open);
            }
            assert!(!self.live);
            self.live = true;
            self.opens += 1;
            self.offset = 0;
            self.reads = 0;
            Ok(7)
        }
        fn read(&mut self, handle: u64, bytes: &mut [u8]) -> Result<usize, ErrorKind> {
            assert_eq!(handle, 7);
            assert!(self.live);
            let call = self.reads;
            self.reads += 1;
            if self.fail_read == Some(call) {
                return Err(ErrorKind::Read);
            }
            if self.invalid_count {
                return Ok(bytes.len() + 1);
            }
            // Real short reads, including a final zero-byte EOF probe.
            let count = bytes.len().min(3).min(self.source.len() - self.offset);
            bytes[..count].copy_from_slice(&self.source[self.offset..self.offset + count]);
            self.offset += count;
            Ok(count)
        }
        fn close(&mut self, handle: u64) -> Result<(), ErrorKind> {
            assert_eq!(handle, 7);
            assert!(self.live);
            self.live = false;
            self.closes += 1;
            if self.fail_close {
                Err(ErrorKind::Close)
            } else {
                Ok(())
            }
        }
        fn command(&mut self, command: Command<'_>) -> u8 {
            // File execution must retire its source handle before any command.
            assert!(!self.live);
            match command {
                Command::Echo(text) => {
                    self.output.push(text.to_vec());
                    0
                }
                Command::Cat(_) => 9,
                Command::Write { path, text, .. } => {
                    self.output.push(path.to_vec());
                    self.output.push(text.to_vec());
                    0
                }
                _ => panic!("unexpected command: {command:?}"),
            }
        }
        fn failed_command(&mut self, line: usize) {
            self.failures.push(line);
        }
    }
    fn fails(source: &[u8], line: usize, kind: ErrorKind) {
        let mut host = TestHost::default();
        assert_eq!(run(&mut host, source), Err(Error { line, kind }));
    }

    #[test]
    fn recursive_source_and_session_exit_are_rejected_before_effects() {
        for source in [
            b"echo before\nsource /USER/X.SH" as &[u8],
            b"echo before\nexit 0",
            b"echo before\nbg gen > /TMP/O",
            b"echo before\npause %1",
            b"echo before\nresume %1",
            b"echo before\nwaitfor %1 0",
            b"echo before\nstop all",
        ] {
            let mut host = TestHost::default();
            assert_eq!(
                run(&mut host, source),
                Err(Error {
                    line: 2,
                    kind: ErrorKind::Parse
                })
            );
            assert!(host.output.is_empty());
        }
    }

    #[test]
    fn sequential_comments_quotes_variables_and_crlf_execute() {
        let mut host = TestHost::default();
        assert_eq!(run(&mut host, b"# config\r\nset NAME 'hello world'\r\necho ${NAME}\nset NAME done\necho \"${NAME}\"\necho x${NAME}\n"), Ok(0));
        assert_eq!(
            host.output,
            [b"hello world".as_slice(), b"done", b"x${NAME}"]
        );
        assert_eq!(run(&mut host, b""), Ok(0));
    }

    #[test]
    fn expansions_are_data_and_preserve_path_and_text_argument_boundaries() {
        let mut host = TestHost::default();
        run(
            &mut host,
            br#"set PATH '/TMP/A B'
set TEXT '"; source /USER/BAD'
write ${PATH} ${TEXT}
"#,
        )
        .unwrap();
        assert_eq!(
            host.output,
            [b"/TMP/A B".as_slice(), b"\"; source /USER/BAD"]
        );
    }

    #[test]
    fn status_branches_repeat_zero_and_nested_blocks_have_execution_semantics() {
        let mut host = TestHost::default();
        let source = b"false\nset X unchanged\nif\necho wrong\nelse\nrepeat 2\ntrue\nif\necho yes\nelse\necho wrong\nend\nend\nend\nrepeat 0\necho wrong\nend\n";
        assert_eq!(run(&mut host, source), Ok(0));
        assert_eq!(host.output, [b"yes", b"yes"]);
        host.output.clear();
        assert_eq!(
            run(
                &mut host,
                b"if\necho initial\nend\nfalse\nif\necho wrong\nend\n"
            ),
            Ok(1)
        );
        assert_eq!(host.output, [b"initial"]);
    }

    #[test]
    fn command_failure_has_a_line_number_and_can_select_else() {
        let mut host = TestHost::default();
        assert_eq!(
            run(
                &mut host,
                b"cat missing\nif\necho wrong\nelse\necho recovered\nend\n"
            ),
            Ok(0)
        );
        assert_eq!(host.failures, [1]);
        assert_eq!(host.output, [b"recovered"]);
        assert_eq!(run(&mut host, b"cat missing"), Ok(9));
    }

    #[test]
    fn all_syntax_is_checked_before_any_effect_including_skipped_branches() {
        for suffix in [
            b"echo 'bad".as_slice(),
            b"end",
            b"if\nelse\nelse\nend",
            b"repeat 1\nelse\nend",
            b"source other",
            b"run init",
            b"set 2BAD x",
            b"if true\nend",
            b"repeat 17\nend",
            b"repeat -1\nend",
            b"repeat 256\nend",
        ] {
            let mut source = b"echo should-not-run\n".to_vec();
            source.extend_from_slice(suffix);
            let mut host = TestHost::default();
            assert!(run(&mut host, &source).is_err(), "{suffix:?}");
            assert!(host.output.is_empty());
        }
        fails(b"false\nif\necho 'bad\nend", 3, ErrorKind::Parse);
        fails(b"echo hi\nif\necho no", 2, ErrorKind::Block);
        fails(b"echo a\0", 1, ErrorKind::Parse);
        fails(b"#\xff", 1, ErrorKind::Parse);
    }

    #[test]
    fn undefined_expansions_stop_at_the_right_line_but_skipped_ones_do_not_run() {
        let mut host = TestHost::default();
        assert_eq!(
            run(&mut host, b"echo before\necho ${MISSING}\necho after"),
            Err(Error {
                line: 2,
                kind: ErrorKind::Expansion
            })
        );
        assert_eq!(host.output, [b"before"]);
        assert_eq!(run(&mut host, b"false\nif\necho ${MISSING}\nend"), Ok(1));
        // Variables/status never persist across invocations, even after errors.
        run(&mut host, b"set OLD x\nfalse").unwrap();
        fails(b"echo ${OLD}", 1, ErrorKind::Expansion);
    }

    #[test]
    fn variable_and_expansion_budgets_reject_exhaustion_without_partial_dispatch() {
        let mut source = Vec::new();
        for index in 0..VARIABLE_MAX {
            source.extend_from_slice(std::format!("set V{index} value\n").as_bytes());
        }
        run(&mut TestHost::default(), &source).unwrap();
        source.extend_from_slice(b"set V0 replaced\necho ${V0}\nset EXTRA x");
        fails(&source, 11, ErrorKind::Variable);
        let mut exact = b"set X '".to_vec();
        exact.extend_from_slice(&[b'x'; VALUE_MAX]);
        exact.extend_from_slice(b"'\necho ${X}");
        let mut host = TestHost::default();
        run(&mut host, &exact).unwrap();
        assert_eq!(host.output, [vec![b'x'; VALUE_MAX]]);
        exact.extend_from_slice(b" ${X}");
        fails(&exact, 2, ErrorKind::Expansion);
        run(
            &mut TestHost::default(),
            b"set ABCDEFGHIJKLMNOP value\necho ${ABCDEFGHIJKLMNOP}",
        )
        .unwrap();
        fails(b"set ABCDEFGHIJKLMNOPQ value", 1, ErrorKind::Parse);
        fails(b"set '' value", 1, ErrorKind::Parse);
        let mut oversized = b"set X '".to_vec();
        oversized.extend_from_slice(&[b'x'; VALUE_MAX + 1]);
        oversized.push(b'\'');
        fails(&oversized, 1, ErrorKind::Variable);
    }

    #[test]
    fn source_line_word_and_nesting_limits_accept_boundaries_and_reject_excess() {
        let mut exact = Vec::new();
        for _ in 0..8 {
            exact.push(b'#');
            exact.extend_from_slice(&[b'x'; 62]);
            exact.push(b'\n');
        }
        assert_eq!(exact.len(), SOURCE_MAX);
        run(&mut TestHost::default(), &exact).unwrap();
        exact.push(b'\n');
        fails(&exact, 0, ErrorKind::SourceLimit);
        run(&mut TestHost::default(), &[b'\n'; LINE_MAX]).unwrap();
        fails(&[b'\n'; LINE_MAX + 1], 65, ErrorKind::LineLimit);
        let mut line = b"echo ".to_vec();
        line.extend_from_slice(&[b'x'; 75]);
        run(&mut TestHost::default(), &line).unwrap();
        line.push(b'x');
        fails(&line, 1, ErrorKind::Parse);
        fails(b"echo a a a a a a a a a a a a a a a a", 1, ErrorKind::Parse);
        run(
            &mut TestHost::default(),
            b"if\nif\nif\nif\nend\nend\nend\nend",
        )
        .unwrap();
        fails(
            b"if\nif\nif\nif\nif\nend\nend\nend\nend\nend",
            5,
            ErrorKind::DepthLimit,
        );
    }

    #[test]
    fn iteration_and_total_work_limits_bound_nested_execution_and_empty_loops() {
        let mut host = TestHost::default();
        run(&mut host, b"repeat 16\necho x\nend").unwrap();
        assert_eq!(host.output.len(), 16);
        assert_eq!(
            run(&mut host, b"repeat 16\nrepeat 16\necho x\nend\nend")
                .unwrap_err()
                .kind,
            ErrorKind::StepLimit
        );
        assert!(host.output.len() < STEP_MAX);
        fails(b"repeat 16\nrepeat 16\nend\nend", 3, ErrorKind::StepLimit);
        // An inner loop is reset on each outer iteration.
        host.output.clear();
        run(&mut host, b"repeat 2\nrepeat 3\necho x\nend\nend").unwrap();
        assert_eq!(host.output.len(), 6);
    }

    #[test]
    fn total_step_budget_accepts_exact_limit_then_rejects_one_more_line() {
        // 1 + 15 * (1 + 7 * 2 + 1) = 241 visits, then 15 empty lines.
        let mut source = b"repeat 15\nrepeat 7\ntrue\nend\nend\n".to_vec();
        source.extend_from_slice(&[b'\n'; 15]);
        assert_eq!(run(&mut TestHost::default(), &source), Ok(0));
        source.push(b'\n');
        fails(&source, 21, ErrorKind::StepLimit);
    }

    #[test]
    fn storage_short_reads_close_before_execution_and_repeated_runs_reclaim() {
        let mut host = TestHost {
            source: b"set X data\nrepeat 2\necho ${X}\nend".to_vec(),
            ..TestHost::default()
        };
        for _ in 0..100 {
            assert_eq!(run_file(&mut host, b"/TMP/A.SH", false), Ok(0));
            assert!(!host.live);
            assert_eq!(host.opens, host.closes);
        }
        assert_eq!(host.output.len(), 200);
    }

    #[test]
    fn loader_closes_after_every_partial_read_failure_and_never_dispatches() {
        for call in 0..=4 {
            let mut host = TestHost {
                source: b"echo abcdefg".to_vec(),
                fail_read: Some(call),
                ..TestHost::default()
            };
            assert_eq!(
                run_file(&mut host, b"A", false),
                Err(Error {
                    line: 0,
                    kind: ErrorKind::Read
                })
            );
            assert_eq!((host.opens, host.closes, host.live), (1, 1, false));
            assert!(host.output.is_empty());
        }
    }

    #[test]
    fn loader_limit_close_parse_and_open_failures_return_without_effects() {
        for (source, close, invalid, expected) in [
            (
                vec![b'x'; SOURCE_MAX + 1],
                false,
                false,
                ErrorKind::SourceLimit,
            ),
            (b"echo hi".to_vec(), true, false, ErrorKind::Close),
            (b"echo 'bad".to_vec(), false, false, ErrorKind::Parse),
            (vec![], false, true, ErrorKind::Read),
        ] {
            let mut host = TestHost {
                source,
                fail_close: close,
                invalid_count: invalid,
                ..TestHost::default()
            };
            assert_eq!(run_file(&mut host, b"A", false).unwrap_err().kind, expected);
            assert_eq!((host.opens, host.closes, host.live), (1, 1, false));
            assert!(host.output.is_empty());
        }
        let mut host = TestHost {
            fail_open: true,
            ..TestHost::default()
        };
        assert_eq!(
            run_file(&mut host, STARTUP_PATH, true).unwrap_err().kind,
            ErrorKind::Open
        );
        host.fail_open = false;
        host.missing = true;
        assert_eq!(run_file(&mut host, STARTUP_PATH, true), Ok(0));
        assert_eq!(
            run_file(&mut host, b"A", false).unwrap_err().kind,
            ErrorKind::Missing
        );
        assert_eq!((host.opens, host.closes), (0, 0));
    }
    #[test]
    fn actual_host_files_execute_and_startup_failure_allows_a_fresh_invocation() {
        use std::{fs, io::Read, path::PathBuf};
        struct DiskHost {
            root: PathBuf,
            file: Option<fs::File>,
            commands: TestHost,
        }
        impl Host for DiskHost {
            fn open(&mut self, path: &[u8]) -> Result<u64, ErrorKind> {
                assert!(self.file.is_none());
                // Fixture paths only: this adapter is not GenOS path authority.
                let name = if path == STARTUP_PATH {
                    "startup.sh"
                } else {
                    "script.sh"
                };
                match fs::File::open(self.root.join(name)) {
                    Ok(file) => {
                        self.file = Some(file);
                        Ok(1)
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        Err(ErrorKind::Missing)
                    }
                    Err(_) => Err(ErrorKind::Open),
                }
            }
            fn read(&mut self, _: u64, bytes: &mut [u8]) -> Result<usize, ErrorKind> {
                self.file
                    .as_mut()
                    .unwrap()
                    .read(bytes)
                    .map_err(|_| ErrorKind::Read)
            }
            fn close(&mut self, _: u64) -> Result<(), ErrorKind> {
                assert!(self.file.take().is_some());
                Ok(())
            }
            fn command(&mut self, command: Command<'_>) -> u8 {
                assert!(self.file.is_none());
                self.commands.command(command)
            }
            fn failed_command(&mut self, line: usize) {
                self.commands.failed_command(line);
            }
        }
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(std::format!("script-files-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut host = DiskHost {
            root: root.clone(),
            file: None,
            commands: TestHost::default(),
        };
        assert_eq!(run_startup(&mut host), Ok(0));
        fs::write(
            root.join("startup.sh"),
            b"set GREETING configured\necho ${GREETING}\n",
        )
        .unwrap();
        assert_eq!(run_startup(&mut host), Ok(0));
        assert_eq!(host.commands.output, [b"configured"]);
        fs::write(root.join("startup.sh"), b"echo forbidden\nif").unwrap();
        assert_eq!(
            run_startup(&mut host),
            Err(Error {
                line: 2,
                kind: ErrorKind::Block
            })
        );
        assert!(host.file.is_none());
        assert_eq!(host.commands.output.len(), 1);
        fs::write(root.join("script.sh"), b"repeat 2\necho recovered\nend").unwrap();
        assert_eq!(run_file(&mut host, b"script.sh", false), Ok(0));
        assert!(host.file.is_none());
        assert_eq!(host.commands.output.len(), 3);
        assert_eq!(host.commands.output[2], b"recovered");
        fs::remove_dir_all(root).unwrap();
    }
}
