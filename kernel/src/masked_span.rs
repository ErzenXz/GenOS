//! BSP-only IF transitions, serialized by the caller with IF clear.
//! A gate clears IF before software runs. IRET can return to arbitrary code.
//! Bracket both with adjacent transitions instead of pretending that the
//! first/last timestamp in a handler includes hardware entry and return.
use core::fmt::Write;

use crate::memory_report::Report;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Cli,
    Gate,
    Syscall,
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
struct Samples {
    count: u64,
    inner: u64,
    upper: u64,
}

impl Samples {
    fn record(&mut self, inner: u64, upper: u64) {
        self.count = self.count.saturating_add(1);
        self.inner = self.inner.max(inner);
        self.upper = self.upper.max(upper);
    }
}

#[derive(Clone, Copy)]
struct Open {
    origin: Origin,
    before: u64,
    inside: u64,
    teardown: Option<u64>,
}

#[derive(Default, Clone, Copy)]
pub struct Meter {
    // None until the first STI. Initial firmware/boot masking is out of scope.
    exit: Option<u64>,
    active: Option<Open>,
    pending: Option<(Open, bool)>,
    cli: Samples,
    gate: Samples,
    syscall: Samples,
    iret: Samples,
    teardown: Samples,
}

impl Meter {
    pub const fn new() -> Self {
        const EMPTY: Samples = Samples {
            count: 0,
            inner: 0,
            upper: 0,
        };
        Self {
            exit: None,
            active: None,
            pending: None,
            cli: EMPTY,
            gate: EMPTY,
            syscall: EMPTY,
            iret: EMPTY,
            teardown: EMPTY,
        }
    }

    /// Only enabled-to-masked transitions enter. Nested CLI keeps its owner.
    /// An IRQ may have occurred between pre_cli and the actual CLI.
    pub fn enter(&mut self, origin: Origin, pre_cli: Option<u64>, now: u64) -> bool {
        let Some(exit) = self.exit else { return false };
        if self.active.is_some()
            || now < exit
            || (origin == Origin::Cli) != pre_cli.is_some()
            || pre_cli.is_some_and(|t| t > now)
        {
            return false;
        }
        if let Some((open, iret)) = self.pending.take() {
            let inner = exit - open.inside;
            let upper = now - open.before;
            match open.origin {
                Origin::Cli => &mut self.cli,
                Origin::Gate => &mut self.gate,
                Origin::Syscall => &mut self.syscall,
            }
            .record(inner, upper);
            if let Some(duration) = open.teardown {
                self.teardown.record(duration, upper);
            }
            if iret {
                self.iret.record(inner, upper);
            }
        }
        self.active = Some(Open {
            origin,
            before: pre_cli.unwrap_or(exit),
            inside: now,
            teardown: None,
        });
        true
    }

    /// Attribute retirement to the enclosing mask, even on refusal. Several
    /// attempts in one continuous span share one bound and retain the longest.
    pub fn teardown(&mut self, start: u64, end: u64) -> bool {
        let Some(open) = self.active.as_mut() else {
            return false;
        };
        if start < open.inside || end < start {
            return false;
        }
        open.teardown = Some(open.teardown.unwrap_or(0).max(end - start));
        true
    }

    /// The next enabled-origin entry witnesses completion, including the
    /// recorder, register pops, STI shadow or actual IRET and any enabled gap.
    pub fn leave(&mut self, iret: bool, now: u64) -> bool {
        if let Some(open) = self.active {
            if now < open.inside {
                return false;
            }
            self.pending = Some((open, iret));
            self.active = None;
        } else if self.exit.is_some() || iret {
            return false;
        }
        self.exit = Some(now);
        true
    }

    pub fn report(&self) -> Result<Report, core::fmt::Error> {
        let mut out = Report::empty();
        for (name, s) in [
            ("CLI", self.cli),
            ("GATE", self.gate),
            ("SYS", self.syscall),
            ("IRET", self.iret),
            ("DROP", self.teardown),
        ] {
            writeln!(
                out,
                "SPAN_{name} n={} inner={} upper={}",
                s.count, s.inner, s.upper
            )?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Origin::*;

    #[test]
    fn cli_dispatch_direct_return_and_nonlocal_exit_include_both_tails() {
        let mut m = Meter::new();
        assert!(m.leave(false, 1));
        assert!(m.enter(Cli, Some(5), 6));
        assert!(m.leave(true, 10));
        assert!(m.enter(Syscall, None, 20));
        assert!(m.leave(true, 25));
        assert!(m.enter(Gate, None, 30));
        assert!(m.leave(false, 40));
        assert!(m.enter(Cli, Some(41), 42));
        assert_eq!((m.cli.inner, m.cli.upper), (4, 15));
        assert_eq!((m.syscall.inner, m.syscall.upper), (5, 20));
        assert_eq!((m.gate.inner, m.gate.upper), (10, 17));
        assert_eq!((m.iret.count, m.iret.upper), (2, 20));
        assert!(m.leave(false, 50));
        assert!(m.enter(Gate, None, 51));
        assert_eq!(m.cli.count, 2);
    }

    #[test]
    fn reject_unpaired_or_backwards_edges_without_losing_the_owner() {
        let mut m = Meter::new();
        assert!(!m.enter(Gate, None, 0));
        assert!(!m.leave(true, 1));
        assert!(m.leave(false, 2));
        assert!(!m.leave(false, 3));
        assert!(!m.enter(Cli, None, 3));
        assert!(!m.enter(Gate, None, 1));
        assert!(m.enter(Gate, None, 4));
        assert!(!m.enter(Cli, Some(5), 6));
        assert!(!m.leave(true, 3));
        assert!(m.leave(true, 7));
        // A CLI was interrupted after its pre-sample.
        assert!(m.enter(Cli, Some(3), 8));
        assert!(m.leave(false, 9));
        assert!(m.enter(Gate, None, 10));
        assert_eq!(m.cli.upper, 7);
        assert_eq!(m.gate.upper, 6);
    }

    #[test]
    fn retirements_share_outer_budget_and_clear_on_reuse() {
        let mut m = Meter::new();
        assert!(m.leave(false, 1));
        assert!(!m.teardown(2, 3));
        assert!(m.enter(Cli, Some(4), 5));
        assert!(!m.teardown(4, 6));
        assert!(!m.teardown(7, 6));
        assert!(m.teardown(6, 11));
        assert!(m.teardown(11, 12));
        assert!(m.leave(false, 15));
        assert!(m.enter(Gate, None, 18));
        assert!(m.leave(true, 25));
        assert!(m.enter(Syscall, None, 30));
        assert_eq!(
            m.teardown,
            Samples {
                count: 1,
                inner: 5,
                upper: 14
            }
        );
    }

    #[test]
    fn exhausted_samples_keep_maximum_and_fit_snapshot() {
        let mut m = Meter::new();
        let mut s = Samples {
            count: u64::MAX,
            ..Samples::default()
        };
        s.record(u64::MAX, u64::MAX);
        assert_eq!(s.count, u64::MAX);
        m.cli = s;
        m.gate = s;
        m.syscall = s;
        m.iret = s;
        m.teardown = s;
        assert!(m.report().is_ok());
    }
}
