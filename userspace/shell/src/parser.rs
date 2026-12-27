//! Bounded ASCII shell words and command classification, separate from authority.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command<'a> {
    Empty,
    Help,
    Uname,
    Net,
    Ping(&'a [u8]),
    Dns {
        kind: crate::dns::RecordType,
        hostname: &'a [u8],
        server: Option<(&'a [u8], &'a [u8])>,
    },
    Mem,
    Clear,
    Pwd,
    Cd(&'a [u8]),
    Source(&'a [u8]),
    Exit(u8),
    Echo(&'a [u8]),
    Ls(&'a [u8]),
    Cat(&'a [u8]),
    Stat(&'a [u8]),
    FileTool {
        operation: u64,
        path: &'a [u8],
        argument: &'a [u8],
        line: u64,
    },
    Touch(&'a [u8]),
    Write {
        path: &'a [u8],
        text: &'a [u8],
        append: bool,
    },
    Mkdir(&'a [u8]),
    Remove(&'a [u8]),
    Run {
        program: &'a [u8],
        argument: &'a [u8],
    },
    RunInit {
        hold: bool,
    },
    Ps,
    Quota(Option<u64>),
    Kill(&'a [u8]),
    Wait(&'a [u8]),
    Unknown,
    Power(u64),
}

/// Input and decoded storage match the terminal's 80-byte command budget.
pub const INPUT_CAPACITY: usize = 80;
pub const WORD_CAPACITY: usize = 16;

/// NUL-separated spellings shared with terminal completion.
macro_rules! command_words {
    ($extra:literal) => {
        concat!("help\0uname\0net\0mem\0clear\0pwd\0cd\0exit\0ps\0ls\0echo\0cat\0stat\0touch\0mkdir\0rm\0write\0append\0run\0head\0wc\0hex\0kill\0wait\0cp\0mv\0edit\0addline\0delline\0source\0ping\0dns\0shutdown\0reboot\0quota\0", $extra).as_bytes()
    };
}
#[cfg(feature = "validation-boot")]
pub const COMMAND_WORDS: &[u8] = command_words!("");
#[cfg(not(feature = "validation-boot"))]
pub const COMMAND_WORDS: &[u8] = command_words!(
    "pause\0resume\0reap\0bg\0jobs\0fg\0cancel\0history\0status\0uptime\0upper\0lower\0match\0"
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    TooLong,
    TooManyWords,
    InvalidByte,
    UnterminatedQuote,
    TrailingEscape,
}

/// Owns decoded bytes so every command borrows storage that outlives dispatch.
/// Spaces delimit words outside quotes. Single quotes preserve all bytes;
/// double quotes and unquoted text accept backslash escaping of the next byte.
/// Adjacent quoted/unquoted fragments form one word, including empty quotes.
/// Expansion, redirection and pipeline interpretation are not performed here.
#[derive(Debug)]
pub struct ParsedLine {
    bytes: [u8; INPUT_CAPACITY],
    words: [(usize, usize); WORD_CAPACITY],
    count: usize,
    len: usize,
}

impl ParsedLine {
    pub fn new(line: &[u8]) -> Result<Self, ParseError> {
        if line.len() > INPUT_CAPACITY {
            return Err(ParseError::TooLong);
        }
        if line.iter().any(|byte| !(b' '..=b'~').contains(byte)) {
            return Err(ParseError::InvalidByte);
        }
        let mut parsed = Self {
            bytes: [0; INPUT_CAPACITY],
            words: [(0, 0); WORD_CAPACITY],
            count: 0,
            len: 0,
        };
        let mut quote = None;
        let mut escaped = false;
        let mut active = false;
        for &byte in line {
            if !active && byte == b' ' {
                if parsed.count != 0 {
                    parsed.bytes[parsed.len] = byte;
                    parsed.len += 1;
                }
                continue;
            }
            if !active {
                if parsed.count == WORD_CAPACITY {
                    return Err(ParseError::TooManyWords);
                }
                parsed.words[parsed.count].0 = parsed.len;
                active = true;
            }
            if escaped {
                parsed.bytes[parsed.len] = byte;
                parsed.len += 1;
                escaped = false;
            } else if byte == b'\\' && quote != Some(b'\'') {
                escaped = true;
            } else if quote == Some(byte) {
                quote = None;
            } else if quote.is_none() && matches!(byte, b'\'' | b'"') {
                quote = Some(byte);
            } else if quote.is_none() && byte == b' ' {
                parsed.words[parsed.count].1 = parsed.len;
                parsed.count += 1;
                active = false;
                // Preserve plain echo/write spacing between words, including
                // repeated separators, without charging leading whitespace.
                parsed.bytes[parsed.len] = byte;
                parsed.len += 1;
            } else {
                parsed.bytes[parsed.len] = byte;
                parsed.len += 1;
            }
        }
        if escaped {
            return Err(ParseError::TrailingEscape);
        }
        if quote.is_some() {
            return Err(ParseError::UnterminatedQuote);
        }
        if active {
            parsed.words[parsed.count].1 = parsed.len;
            parsed.count += 1;
        }
        Ok(parsed)
    }

    fn word(&self, index: usize) -> &[u8] {
        let (start, end) = self.words[index];
        &self.bytes[start..end]
    }

    fn text(&self, index: usize) -> &[u8] {
        &self.bytes[self.words[index].0..self.len]
    }

    pub fn command(&self) -> Command<'_> {
        if self.count == 0 {
            return Command::Empty;
        }
        let verb = self.word(0);
        // Share byte comparison across verbs instead of expanding a separate
        // branch tree per spelling inside the fixed-size native shell image.
        // Unknown verbs share installed-program dispatch with the utility
        // shortcuts. Invalid built-in syntax never falls through to launch.
        let opcode = command_opcode(verb);
        const ARITY: [(u8, u8); 36] = [
            (1, 1),
            (1, 1),
            (1, 1),
            (1, 1),
            (1, 1),
            (1, 1),
            (1, 2),
            (1, 2),
            (1, 1),
            (1, 2),
            (1, 16),
            (2, 2),
            (2, 2),
            (2, 2),
            (2, 2),
            (2, 2),
            (2, 16),
            (2, 16),
            (2, 3),
            (2, 2),
            (2, 2),
            (2, 2),
            (2, 2),
            (2, 2),
            (3, 3),
            (3, 3),
            (4, 16),
            (3, 16),
            (3, 3),
            (2, 2), // source
            (2, 2), // ping
            (2, 5), // dns; optional --aaaa and optional server/port
            (1, 1), // shutdown
            (1, 1), // reboot
            (1, 2), // quota
            (2, 2), // installed program
        ];
        let (minimum, maximum) = ARITY[opcode];
        if self.count < usize::from(minimum) || self.count > usize::from(maximum) {
            return Command::Unknown;
        }
        let argument = (self.count == 2).then(|| self.word(1));
        match opcode {
            34 => match argument {
                Some(value) => parse_exit_code(value).map_or(Command::Unknown, |limit| {
                    Command::Quota(Some(u64::from(limit)))
                }),
                None => Command::Quota(None),
            },
            32 | 33 => Command::Power((opcode - 32) as u64),
            0 => Command::Help,
            1 => Command::Uname,
            2 => Command::Net,
            3 => Command::Mem,
            4 => Command::Clear,
            5 => Command::Pwd,
            6 => Command::Cd(argument.unwrap_or(b"/")),
            7 => {
                if let Some(code) = argument {
                    parse_exit_code(code).map_or(Command::Unknown, Command::Exit)
                } else {
                    Command::Exit(0)
                }
            }
            8 => Command::Ps,
            9 => Command::Ls(argument.unwrap_or(b".")),
            10 => Command::Echo(if self.count == 1 { b"" } else { self.text(1) }),
            11 => Command::Cat(self.word(1)),
            12 => Command::Stat(self.word(1)),
            13 => Command::Touch(self.word(1)),
            14 => Command::Mkdir(self.word(1)),
            15 => Command::Remove(self.word(1)),
            16 | 17 => Command::Write {
                path: self.word(1),
                text: if self.count >= 3 { self.text(2) } else { b"" },
                append: opcode == 17,
            },
            18 => {
                if self.word(1) == b"init" {
                    if self.count == 2 {
                        Command::RunInit { hold: false }
                    } else if self.word(2) == b"hold" {
                        Command::RunInit { hold: true }
                    } else {
                        Command::Unknown
                    }
                } else if self.count == 3 {
                    Command::Run {
                        program: self.word(1),
                        argument: self.word(2),
                    }
                } else {
                    Command::Unknown
                }
            }
            19..=21 | 35 => Command::Run {
                program: verb,
                argument: self.word(1),
            },
            22 => Command::Kill(self.word(1)),
            23 => Command::Wait(self.word(1)),
            24..=28 => self.file_tool_command(opcode),
            29 => Command::Source(self.word(1)),
            30 => Command::Ping(self.word(1)),
            31 => {
                let aaaa = self.word(1) == b"--aaaa";
                let first = 1 + usize::from(aaaa);
                if self.count != first + 1 && self.count != first + 3 {
                    return Command::Unknown;
                }
                Command::Dns {
                    kind: if aaaa {
                        crate::dns::RecordType::Aaaa
                    } else {
                        crate::dns::RecordType::A
                    },
                    hostname: self.word(first),
                    server: (self.count == first + 3)
                        .then(|| (self.word(first + 1), self.word(first + 2))),
                }
            }
            _ => Command::Unknown,
        }
    }

    #[inline(never)]
    fn file_tool_command(&self, opcode: usize) -> Command<'_> {
        let line = if matches!(opcode, 26 | 28) {
            let Some(line) = parse_line_number(self.word(2)) else {
                return Command::Unknown;
            };
            line
        } else {
            0
        };
        let argument = match opcode {
            24 | 25 => self.word(2),
            26 => self.text(3),
            27 => self.text(2),
            _ => b"",
        };
        // The five admitted command opcodes follow the ABI operation order.
        Command::FileTool {
            operation: (opcode - 24) as u64,
            path: self.word(1),
            argument,
            line,
        }
    }
}

fn parse_line_number(input: &[u8]) -> Option<u64> {
    decimal(input).filter(|value| (1..=1048576).contains(value))
}

#[inline(never)]
pub fn decimal(input: &[u8]) -> Option<u64> {
    if input.is_empty() {
        return None;
    }
    let mut value = 0u64;
    for &byte in input {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    Some(value)
}

// Keep lookup's iterator/comparison register pressure separate from command
// construction so the complete native shell fits its fixed executable budget.
#[inline(never)]
fn command_opcode(verb: &[u8]) -> usize {
    COMMAND_WORDS
        .split(|byte| *byte == 0)
        .take(35) // Only the base spellings have parser opcodes.
        .position(|candidate| candidate == verb)
        .unwrap_or(35)
}

fn parse_exit_code(input: &[u8]) -> Option<u8> {
    if input.is_empty() || input.len() > 3 {
        return None;
    }
    input.iter().try_fold(0u8, |value, byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        value.checked_mul(10)?.checked_add(byte - b'0')
    })
}

// Script expansion is separate from interactive classification.
#[cfg(any(test, feature = "scripting"))]
impl ParsedLine {
    pub(crate) fn script_word(&self, index: usize) -> &[u8] {
        let (start, end) = self.words[index];
        &self.bytes[start..end]
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    // Substitution preserves argument boundaries: variable bytes are data and
    // never become quotes, escapes, extra arguments or a new command verb.
    pub(crate) fn substitute<'a>(
        &self,
        mut lookup: impl FnMut(&[u8]) -> Result<&'a [u8], ()>,
    ) -> Result<Self, ()> {
        let mut result = Self::new(b"").map_err(|_| ())?;
        for index in 0..self.count {
            let word = self.script_word(index);
            let bytes = if index != 0 && word.starts_with(b"${") && word.ends_with(b"}") {
                lookup(&word[2..word.len() - 1])?
            } else {
                word
            };
            let separator = usize::from(index != 0);
            if result.len + separator + bytes.len() > INPUT_CAPACITY {
                return Err(());
            }
            if separator != 0 {
                result.bytes[result.len] = b' ';
                result.len += 1;
            }
            result.words[index].0 = result.len;
            result.bytes[result.len..result.len + bytes.len()].copy_from_slice(bytes);
            result.len += bytes.len();
            result.words[index].1 = result.len;
            result.count += 1;
        }
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Batch {
    Pause,
    Resume,
    Stop,
    Reap,
}

// `contains` links core's word-at-a-time search, about 460 bytes of the shell's
// fixed 32 KiB text budget, to scan inputs of at most one command line.
#[allow(clippy::manual_contains)]
pub fn has_space(bytes: &[u8]) -> bool {
    bytes.iter().any(|&byte| byte == b' ')
}

pub fn job_batch(line: &[u8]) -> Option<Batch> {
    // A byte-string pattern compiles to one compare and branch per byte. Shared
    // slice equality keeps command words inside the fixed executable budget.
    if line == b"pause all" {
        Some(Batch::Pause)
    } else if line == b"resume all" {
        Some(Batch::Resume)
    } else if line == b"stop all" {
        Some(Batch::Stop)
    } else if line == b"reap" {
        Some(Batch::Reap)
    } else {
        None
    }
}

/// A wait budget counts one-tick sleeps. Zero performs one nonblocking poll.
pub fn wait_budget(input: &[u8]) -> Option<(u64, u64)> {
    let input = input.trim_ascii();
    let split = input.iter().position(u8::is_ascii_whitespace)?;
    let id = decimal(&input[..split])?;
    let ticks = decimal(input[split..].trim_ascii_start())?;
    (id != 0 && ticks <= 1000).then_some((id, ticks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_search_checks_every_position_and_only_spaces() {
        assert!(!has_space(b""));
        assert!(!has_space(b"a\tb\n"));
        for index in 0..20 {
            let mut bytes = [b'x'; 20];
            assert!(!has_space(&bytes));
            bytes[index] = b' ';
            assert!(has_space(&bytes));
        }
    }

    #[test]
    fn job_batches_and_wait_budgets_require_explicit_targets() {
        assert_eq!(job_batch(b"stop all"), Some(Batch::Stop));
        assert_eq!(job_batch(b"pause all"), Some(Batch::Pause));
        assert_eq!(job_batch(b"resume all"), Some(Batch::Resume));
        for line in [
            b"stop".as_slice(),
            b"stop 0",
            b"stop all 2",
            b"stop allx",
            b"stop  all",
        ] {
            assert_eq!(job_batch(line), None);
        }
        assert_eq!(wait_budget(b"1 0"), Some((1, 0)));
        assert_eq!(wait_budget(b" 27  1000"), Some((27, 1000)));
        for args in [
            b"1".as_slice(),
            b"0 1",
            b"1 -1",
            b"2 1001",
            b"2 1 3",
            b"18446744073709551616 2",
        ] {
            assert_eq!(wait_budget(args), None);
        }
    }

    #[test]
    fn power_commands_require_no_arguments() {
        assert_eq!(
            ParsedLine::new(b"shutdown").unwrap().command(),
            Command::Power(0)
        );
        assert_eq!(
            ParsedLine::new(b"reboot").unwrap().command(),
            Command::Power(1)
        );
        for line in [
            b"shutdown now".as_slice(),
            b"reboot 0",
            b"reboot --force",
            b"shutdown reboot",
        ] {
            assert_eq!(ParsedLine::new(line).unwrap().command(), Command::Unknown);
        }
    }

    #[test]
    fn network_tools_require_exact_bounded_arguments() {
        assert_eq!(
            ParsedLine::new(b"ping 10.0.2.2").unwrap().command(),
            Command::Ping(b"10.0.2.2")
        );
        assert_eq!(
            ParsedLine::new(b"dns genos.test").unwrap().command(),
            Command::Dns {
                kind: crate::dns::RecordType::A,
                hostname: b"genos.test",
                server: None
            }
        );
        assert_eq!(
            ParsedLine::new(b"dns genos.test 10.0.2.2 18082")
                .unwrap()
                .command(),
            Command::Dns {
                kind: crate::dns::RecordType::A,
                hostname: b"genos.test",
                server: Some((b"10.0.2.2", b"18082"))
            }
        );
        for line in [
            b"dns --aaaa genos.test".as_slice(),
            b"dns --aaaa genos.test 10.0.2.2 18082",
        ] {
            assert_eq!(
                ParsedLine::new(line).unwrap().command(),
                Command::Dns {
                    kind: crate::dns::RecordType::Aaaa,
                    hostname: b"genos.test",
                    server: if line.ends_with(b"18082") {
                        Some((b"10.0.2.2".as_slice(), b"18082".as_slice()))
                    } else {
                        None
                    },
                }
            );
        }
        for line in [
            b"ping".as_slice(),
            b"ping a b",
            b"dns",
            b"dns a b",
            b"dns a b c d",
            b"dns --aaaa",
            b"dns --aaaa a b",
            b"dns --aaaa a b c d",
        ] {
            assert_eq!(ParsedLine::new(line).unwrap().command(), Command::Unknown);
        }
    }

    #[test]
    fn source_requires_one_path_and_never_falls_through_to_launch() {
        assert_eq!(
            ParsedLine::new(b"source '/USER/A B.SH'").unwrap().command(),
            Command::Source(b"/USER/A B.SH")
        );
        for line in [b"source" as &[u8], b"source one two"] {
            assert_eq!(ParsedLine::new(line).unwrap().command(), Command::Unknown);
        }
    }

    #[test]
    fn file_tools_preserve_arguments_and_reject_invalid_builtin_syntax() {
        for (input, operation, path, argument, line) in [
            (
                b"cp './A' ../B".as_slice(),
                genos_user_runtime::FILE_TOOL_COPY,
                b"./A".as_slice(),
                b"../B".as_slice(),
                0,
            ),
            (b"mv A B", genos_user_runtime::FILE_TOOL_MOVE, b"A", b"B", 0),
            (
                b"edit A 1048576 two  words",
                genos_user_runtime::FILE_TOOL_REPLACE,
                b"A",
                b"two  words",
                1048576,
            ),
            (
                b"edit A 1 \"\"",
                genos_user_runtime::FILE_TOOL_REPLACE,
                b"A",
                b"",
                1,
            ),
            (
                b"addline A 'new text'",
                genos_user_runtime::FILE_TOOL_APPEND,
                b"A",
                b"new text",
                0,
            ),
            (
                b"delline A 2",
                genos_user_runtime::FILE_TOOL_DELETE,
                b"A",
                b"",
                2,
            ),
        ] {
            assert_eq!(
                ParsedLine::new(input).unwrap().command(),
                Command::FileTool {
                    operation,
                    path,
                    argument,
                    line
                }
            );
        }
        for input in [
            b"cp".as_slice(),
            b"cp A",
            b"cp A B C",
            b"mv A",
            b"edit A 0 x",
            b"edit A 1048577 x",
            b"edit A -1 x",
            b"edit A 18446744073709551616 x",
            b"edit A 1",
            b"addline A",
            b"delline A 1 x",
            b"delline A x",
        ] {
            assert_eq!(ParsedLine::new(input).unwrap().command(), Command::Unknown);
        }
    }

    #[test]
    fn directory_commands_preserve_paths_for_kernel_resolution() {
        for (line, expected) in [
            (b"pwd".as_slice(), Command::Pwd),
            (b"cd", Command::Cd(b"/")),
            (b"cd '..'", Command::Cd(b"..")),
            (b"cd /USER/../..", Command::Cd(b"/USER/../..")),
            (b"ls", Command::Ls(b".")),
            (b"ls ../USER", Command::Ls(b"../USER")),
            (b"pwd extra", Command::Unknown),
            (b"cd A B", Command::Unknown),
        ] {
            assert_eq!(ParsedLine::new(line).unwrap().command(), expected);
        }
    }

    #[test]
    fn quotes_and_escapes_decode_before_command_classification() {
        let line = ParsedLine::new(br#"write '/TMP/A B' "hello  world" more\ text"#).unwrap();
        assert_eq!(
            line.command(),
            Command::Write {
                path: b"/TMP/A B",
                text: b"hello  world more text",
                append: false,
            }
        );
        let line = ParsedLine::new(br#"echo a"b c"'d' \' \" \\ 'x\y' "x\ y""#).unwrap();
        assert_eq!(line.command(), Command::Echo(br#"ab cd ' " \ x\y x y"#));
        let line = ParsedLine::new(br#"touch """#).unwrap();
        assert_eq!(line.command(), Command::Touch(b""));
        let line = ParsedLine::new(b"  write A  hello  world").unwrap();
        assert_eq!(
            line.command(),
            Command::Write {
                path: b"A",
                text: b"hello  world",
                append: false,
            }
        );
        assert_eq!(
            ParsedLine::new(br#""exit" '255'"#).unwrap().command(),
            Command::Exit(255)
        );
        assert_eq!(
            ParsedLine::new(b"cat A B").unwrap().command(),
            Command::Unknown
        );
    }

    #[test]
    fn quoted_parent_components_reach_the_authority_layer_unchanged() {
        for line in [
            br#"cat '/../../USER/A'"#.as_slice(),
            br#"cat "/../../USER/A""#,
        ] {
            assert_eq!(
                ParsedLine::new(line).unwrap().command(),
                Command::Cat(b"/../../USER/A")
            );
        }
        assert_eq!(
            ParsedLine::new(br#"touch '..'"#).unwrap().command(),
            Command::Touch(b"..")
        );
    }

    #[test]
    fn malformed_words_fail_before_dispatch_and_leave_no_parser_state() {
        for line in [b"echo 'open".as_slice(), b"echo \"open"] {
            assert_eq!(
                ParsedLine::new(line).unwrap_err(),
                ParseError::UnterminatedQuote
            );
        }
        for line in [b"echo \\".as_slice(), b"echo \"x\\"] {
            assert_eq!(
                ParsedLine::new(line).unwrap_err(),
                ParseError::TrailingEscape
            );
        }
        for line in [b"echo\tx".as_slice(), b"echo\nx", b"echo\0x", b"echo \xff"] {
            assert_eq!(ParsedLine::new(line).unwrap_err(), ParseError::InvalidByte);
        }
        assert_eq!(
            ParsedLine::new(b"echo good").unwrap().command(),
            Command::Echo(b"good")
        );
    }

    #[test]
    fn line_and_word_budgets_accept_exact_limits_and_reject_exhaustion() {
        let exact = [b'x'; INPUT_CAPACITY];
        assert!(ParsedLine::new(&exact).is_ok());
        assert_eq!(
            ParsedLine::new(&[b'x'; INPUT_CAPACITY + 1]).unwrap_err(),
            ParseError::TooLong
        );
        let words = b"x ".repeat(WORD_CAPACITY);
        assert!(ParsedLine::new(&words).is_ok());
        let words = b"x ".repeat(WORD_CAPACITY + 1);
        assert_eq!(
            ParsedLine::new(&words).unwrap_err(),
            ParseError::TooManyWords
        );
        // Empty quoted words still consume the bounded word table.
        let words = b"'' ".repeat(WORD_CAPACITY + 1);
        assert_eq!(
            ParsedLine::new(&words).unwrap_err(),
            ParseError::TooManyWords
        );
        assert_eq!(ParsedLine::new(b"  ").unwrap().command(), Command::Empty);
    }

    #[test]
    fn exit_accepts_only_a_bounded_unsigned_status() {
        assert_eq!(
            ParsedLine::new(b"exit").unwrap().command(),
            Command::Exit(0)
        );
        // Trailing separators do not create an argument; an explicit empty
        // quoted argument below still fails status validation.
        assert_eq!(
            ParsedLine::new(b"exit ").unwrap().command(),
            Command::Exit(0)
        );
        assert_eq!(
            ParsedLine::new(b"exit 1").unwrap().command(),
            Command::Exit(1)
        );
        assert_eq!(
            ParsedLine::new(b"exit 255").unwrap().command(),
            Command::Exit(255)
        );
        for line in [
            b"exit 256".as_slice(),
            b"exit \"\"",
            b"exit -1",
            b"exit 1 2",
            b"exit 0000",
            b"exit +1",
        ] {
            assert_eq!(ParsedLine::new(line).unwrap().command(), Command::Unknown);
        }
    }

    #[test]
    fn parsing_preserves_plain_argument_bytes_and_rejects_unadvertised_syntax() {
        assert_eq!(ParsedLine::new(b"ls").unwrap().command(), Command::Ls(b"."));
        assert_eq!(
            ParsedLine::new(b"write /USER/A.TXT  hello  world")
                .unwrap()
                .command(),
            Command::Write {
                path: b"/USER/A.TXT",
                text: b"hello  world",
                append: false
            }
        );
        assert_eq!(
            ParsedLine::new(b"append A x").unwrap().command(),
            Command::Write {
                path: b"A",
                text: b"x",
                append: true
            }
        );
        assert_eq!(
            ParsedLine::new(b"run init hold").unwrap().command(),
            Command::RunInit { hold: true }
        );
        assert_eq!(
            ParsedLine::new(b"run init other").unwrap().command(),
            Command::Unknown
        );
        assert_eq!(
            ParsedLine::new(b"echo\tunsafe").unwrap_err(),
            ParseError::InvalidByte
        );
        assert_eq!(ParsedLine::new(b"").unwrap().command(), Command::Empty);
    }
    #[test]
    fn storage_launch_preserves_one_quoted_argument_and_rejects_extra_words() {
        for name in [b"head".as_slice(), b"wc", b"hex"] {
            let mut input = std::vec::Vec::from(name);
            input.extend_from_slice(b" '/USER/two words'");
            let parsed = ParsedLine::new(&input).unwrap();
            assert_eq!(
                parsed.command(),
                Command::Run {
                    program: name,
                    argument: b"/USER/two words"
                }
            );
        }
        let parsed = ParsedLine::new(b"run custom 'relative path'").unwrap();
        assert_eq!(
            parsed.command(),
            Command::Run {
                program: b"custom",
                argument: b"relative path"
            }
        );
        for input in [
            b"wc".as_slice(),
            b"head a b",
            b"run wc",
            b"run wc a b",
            b"run init other",
        ] {
            assert_eq!(ParsedLine::new(input).unwrap().command(), Command::Unknown);
        }
    }

    #[test]
    fn arbitrary_installed_names_do_not_require_a_shell_command_entry() {
        for name in [b"custom".as_slice(), b"C2-NAMED", b"0123456789_-abcd"] {
            assert!(!COMMAND_WORDS
                .split(|byte| *byte == 0)
                .any(|word| word == name));
            let mut input = name.to_vec();
            input.extend_from_slice(br#" 'relative path'"#);
            let parsed = ParsedLine::new(&input).unwrap();
            assert_eq!(
                parsed.command(),
                Command::Run {
                    program: name,
                    argument: b"relative path"
                }
            );
        }
        for input in [
            b"custom".as_slice(),
            b"custom a b",
            b"pwd a",
            b"cd a b",
            b"run init other",
        ] {
            assert_eq!(ParsedLine::new(input).unwrap().command(), Command::Unknown);
        }
        let parsed = ParsedLine::new(br#"custom """#).unwrap();
        assert_eq!(
            parsed.command(),
            Command::Run {
                program: b"custom",
                argument: b""
            }
        );
    }

    #[test]
    fn external_name_spelling_reaches_kernel_admission_without_normalization() {
        for name in [
            b"".as_slice(),
            b"../custom",
            b"/custom",
            b"custom.app",
            b"bad name",
            b"abcdefghijklmnopq",
        ] {
            let mut input = b"'".to_vec();
            input.extend_from_slice(name);
            input.extend_from_slice(b"' a");
            let parsed = ParsedLine::new(&input).unwrap();
            assert_eq!(
                parsed.command(),
                Command::Run {
                    program: name,
                    argument: b"a"
                }
            );
        }
    }
    #[test]
    fn quota_syntax_is_bounded_and_not_program_dispatch() {
        assert_eq!(
            ParsedLine::new(b"quota").unwrap().command(),
            Command::Quota(None)
        );
        for limit in 0..=255 {
            let input = std::format!("quota {limit}");
            assert_eq!(
                ParsedLine::new(input.as_bytes()).unwrap().command(),
                Command::Quota(Some(limit))
            );
        }
        for input in [
            b"quota 256".as_slice(),
            b"quota 257",
            b"quota 99999999999999999999",
            b"quota -1",
            b"quota ''",
            b"quota x",
            b"quota 1 2",
        ] {
            assert_eq!(ParsedLine::new(input).unwrap().command(), Command::Unknown);
        }
    }
}
