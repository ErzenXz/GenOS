//! Bounded syntax admission for foreground stream execution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    EmptyStage,
    TooManyStages,
    TooLong,
    InvalidRedirect,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan<'a> {
    pub stages: [&'a [u8]; 4],
    pub count: usize,
    pub input: Option<&'a [u8]>,
    pub output: Option<&'a [u8]>,
    pub append: bool,
}

/// Preserve the plain command parser's quoted/escaped literal operators.
/// Once an unquoted operator is present, pipeline admission owns the whole line.
pub fn has_operators(line: &[u8]) -> bool {
    let mut quote = None;
    let mut escape = false;
    for &byte in line {
        if escape {
            escape = false;
        } else if byte == b'\\' && quote != Some(b'\'') {
            escape = true;
        } else if Some(byte) == quote {
            quote = None;
        } else if quote.is_none() {
            if matches!(byte, b'\'' | b'"') {
                quote = Some(byte);
            } else if matches!(byte, b'|' | b'<' | b'>') {
                return true;
            }
        }
    }
    false
}

pub fn trim(mut bytes: &[u8]) -> &[u8] {
    while bytes.first() == Some(&b' ') {
        bytes = &bytes[1..];
    }
    while bytes.last() == Some(&b' ') {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

/// Plain ASCII only. Input is allowed on the first stage, output on the last.
/// Redirects follow the command; duplicates, empty targets and interior edges
/// with redirects fail before a caller could acquire resources.
pub fn parse(line: &[u8]) -> Result<Plan<'_>, ParseError> {
    if line.len() > 80 {
        return Err(ParseError::TooLong);
    }
    if line
        .iter()
        .any(|b| !(b' '..=b'~').contains(b) || b"'\"\\;&".contains(b))
    {
        return Err(ParseError::Unsupported);
    }
    let mut plan = Plan {
        stages: [&[]; 4],
        count: 0,
        input: None,
        output: None,
        append: false,
    };
    let mut output_stage = 0;
    for part in line.split(|b| *b == b'|') {
        if plan.count == 4 {
            return Err(ParseError::TooManyStages);
        }
        let part = trim(part);
        let command_end = part
            .iter()
            .position(|b| matches!(b, b'<' | b'>'))
            .unwrap_or(part.len());
        let command = trim(&part[..command_end]);
        if command.is_empty() {
            return Err(ParseError::EmptyStage);
        }
        let mut rest = &part[command_end..];
        while !rest.is_empty() {
            let input = rest[0] == b'<';
            rest = &rest[1..];
            let append = !input && rest.first() == Some(&b'>');
            if append {
                rest = &rest[1..];
            }
            let end = rest
                .iter()
                .position(|b| matches!(b, b'<' | b'>'))
                .unwrap_or(rest.len());
            let target = trim(&rest[..end]);
            if target.is_empty() || target.iter().any(|&byte| byte == b' ') {
                return Err(ParseError::InvalidRedirect);
            }
            if input {
                if plan.count != 0 || plan.input.replace(target).is_some() {
                    return Err(ParseError::InvalidRedirect);
                }
            } else {
                if plan.output.replace(target).is_some() {
                    return Err(ParseError::InvalidRedirect);
                }
                plan.append = append;
                output_stage = plan.count;
            }
            rest = trim(&rest[end..]);
        }
        plan.stages[plan.count] = command;
        plan.count += 1;
    }
    // Output encountered before the last stage is refused even if that stage
    // had an input redirect or another output (duplicates already rejected).
    if plan.output.is_some() && output_stage + 1 != plan.count {
        return Err(ParseError::InvalidRedirect);
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dispatch_preserves_literal_operators_and_plain_parser_errors() {
        for line in [
            b"echo 'a|b'" as &[u8],
            br"echo \|",
            b"echo \"<>\"",
            b"echo 'unfinished|",
        ] {
            assert!(!has_operators(line));
        }
        for line in [b"a | b" as &[u8], b"cat <x", b"cat >>x", b"'a'|b"] {
            assert!(has_operators(line));
        }
    }
    #[test]
    fn plans_three_stages_and_redirect_modes_without_copying_arguments() {
        let plan = parse(b"cat < /USER/A | upper | cat >> /USER/B").unwrap();
        assert_eq!(plan.count, 3);
        assert_eq!(plan.stages, [b"cat" as &[u8], b"upper", b"cat", b""]);
        assert_eq!(plan.input, Some(b"/USER/A" as &[u8]));
        assert_eq!(plan.output, Some(b"/USER/B" as &[u8]));
        assert!(plan.append);
        assert!(!parse(b"echo hello > /USER/B").unwrap().append);
        assert_eq!(parse(b"a|b|c|d").unwrap().count, 4);
    }
    #[test]
    fn output_location_tracking_preserves_admission_and_error_precedence() {
        for line in [b"a >x | b" as &[u8], b"a <y >x | b", b"a | b >>x | c"] {
            assert_eq!(parse(line), Err(ParseError::InvalidRedirect));
        }
        for line in [b"a >x |" as &[u8], b"a >x || b"] {
            assert_eq!(parse(line), Err(ParseError::EmptyStage));
        }
        assert_eq!(parse(b"a >x|b|c|d|e"), Err(ParseError::TooManyStages));
        for line in [b"a >x" as &[u8], b"a <y | b >x", b"a|b|c|d >>x"] {
            assert!(parse(line).is_ok());
        }
    }
    #[test]
    fn rejects_malformed_unsupported_and_exhausted_plans() {
        for input in [b"" as &[u8], b"|a", b"a|", b"a||b", b">file"] {
            assert_eq!(parse(input), Err(ParseError::EmptyStage));
        }
        for input in [
            b"a >" as &[u8],
            b"a >x >y",
            b"a <x <y",
            b"a|b <x",
            b"a >x|b",
            b"a >x|b <y",
            b"a <<<x",
            b"a >>>x",
            b"a >x y",
        ] {
            assert_eq!(parse(input), Err(ParseError::InvalidRedirect));
        }
        assert_eq!(parse(b"a|b|c|d|e"), Err(ParseError::TooManyStages));
        assert_eq!(parse(&[b'a'; 81]), Err(ParseError::TooLong));
        assert!(parse(&[b'a'; 80]).is_ok());
        for input in [b"a; b" as &[u8], b"a &", b"a 'x'", b"a\tb", b"a\\x"] {
            assert_eq!(parse(input), Err(ParseError::Unsupported));
        }
    }
}
