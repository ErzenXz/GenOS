//! Ordered evidence for the real shell in a normal (non-validation) image.
//! Each response must arrive after its command; boot markers are exact lines.

pub const FORBIDDEN: &[&str] = &[
    "BOOT_MODE validation",
    "FRAME_BUFFER_USE_READY",
    "FRAME_USER_SHARING_READY",
    "USER_ELF_VALIDATED",
    "PROCESS_GENERATION_STRESS_READY",
    "RUNTIME_ROLLBACK_READY",
    "CONSOLE_TRANSCRIPT_READY",
    "USER_SOCKET_CAPABILITY_READY",
    "SDK_APPLICATION_READY",
    "SCHED_DISPATCH_BENCH",
    "SUPERVISOR_CLEANUP_READY",
    "USER_STREAMS_READY",
    "NATIVE_SPAWN_RUNTIME_READY",
    "NATIVE_SPAWN_RUNTIME_ROLLBACK",
    "NATIVE_SPAWN_UTILITIES_READY",
    "SECURITY_GRANTED_SPAWN_READY",
    "SECURITY_SANDBOX_READY",
    "SECURITY_VFS_REVALIDATION_READY",
    "SECURITY_SERVICE_AUTHORITY_READY",
    "USER_SERVICE_GROUPS_READY",
    "USER_POWER_AUTHORITY_OK",
    "USER_POWER_SERVICES_OK",
    "USER_SERVICE_ROLLBACK_READY",
    "USER_SERVICE_CONSOLE_READY",
    "USER_SERVICE_CONSOLE_PRESSURE_READY",
    "USER_FILE_TOOLS_OK",
    "USER_SOCKET_REQUEST_AUTHORITY_OK",
    "USER_FILE_TOOLS_CANCEL_OK",
    "USER_XSTATE_OK",
    "USER_XSTATE_PHASES_OK",
    "USER_XSTATE_ROLLBACK_OK",
    "USER_XSTATE_PREEMPTIONS",
    "USER_CPU_CONTEXT_OK",
    "STORED_PROGRAM_CLEANUP_READY",
    "PIPELINE_SPAWN_READY",
    "CONSOLE_MODE_READY",
    "PIPELINE_SPAWN_ROLLBACK",
    "STORED_PROGRAM_ROLLBACK",
    "USER_INTEGER_",
];

#[derive(Clone, Copy)]
enum Reply {
    Exact(&'static str),
    Prefix(&'static str),
    Lines(&'static [&'static str]),
    Network,
    Nic(&'static str, &'static str),
}
impl Reply {
    fn text(self, network: bool) -> &'static str {
        match self {
            Self::Exact(text) | Self::Prefix(text) => text,
            Self::Lines(lines) => lines.last().copied().unwrap_or(""),
            Self::Nic(online, offline) => {
                if network {
                    online
                } else {
                    offline
                }
            }
            Self::Network if network => "network online - DHCP configuration available",
            Self::Network => "network unavailable",
        }
    }
    fn matches(self, line: &str, network: bool) -> bool {
        let text = self.text(network);
        match self {
            Self::Prefix(_) => line.starts_with(text),
            _ => line == text,
        }
    }
}

const STEPS: &[(&str, Reply)] = &[
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("cat /USER/SHELL.TXT\r", Reply::Exact("file unavailable")),
    ("cat /USER/APP.TXT\r", Reply::Exact("file unavailable")),
    (
        "uname\r",
        Reply::Exact("GenOS v0.56 ring3-shell x86_64 ABI 19"),
    ),
    (
        "echo \"two words\" 'and more' escaped\\ space\r",
        Reply::Exact("two words and more escaped space"),
    ),
    (
        "echo 'unfinished\r",
        Reply::Exact("malformed command quoting"),
    ),
    (
        "echo trailing\\\r",
        Reply::Exact("malformed command quoting"),
    ),
    (
        "echo a a a a a a a a a a a a a a a a\r",
        Reply::Exact("command exceeds parser limits"),
    ),
    (
        "touch '/USER/..'\r",
        Reply::Exact("file change denied; use /USER/FILE"),
    ),
    ("cat '/..'\r", Reply::Exact("file unavailable")),
    ("echo recovered\r", Reply::Exact("recovered")),
    ("net\r", Reply::Network),
    ("ping invalid\r", Reply::Exact("invalid network endpoint")),
    ("dns bad..name\r", Reply::Exact("dns invalid hostname")),
    (
        "dns genos.test 10.0.2.2 65536\r",
        Reply::Exact("invalid network endpoint"),
    ),
    (
        "ping 10.0.2.2\r",
        Reply::Nic("ping reply", "network unavailable"),
    ),
    (
        "dns genos.test 10.0.2.2 18082\r",
        Reply::Nic("dns A 192.0.2.42", "network unavailable"),
    ),
    (
        "dns wrong.test 10.0.2.2 18082\r",
        Reply::Nic("dns invalid response", "network unavailable"),
    ),
    (
        "dns silent.test 10.0.2.2 18082\r",
        Reply::Nic("dns no response", "network unavailable"),
    ),
    (
        "ping 192.0.2.1\r",
        Reply::Nic("ping no reply", "network unavailable"),
    ),
    (
        "dns genos.test 10.0.2.2 18082\r",
        Reply::Nic("dns A 192.0.2.42", "network unavailable"),
    ),
    (
        "ping 10.0.2.2\r",
        Reply::Nic("ping reply", "network unavailable"),
    ),
    (
        "dns --aaaa bad..name\r",
        Reply::Exact("dns invalid hostname"),
    ),
    (
        "dns --aaaa genos.test 10.0.2.2 18082\r",
        Reply::Nic(
            "dns AAAA 2001:0db8:0000:0000:0000:0000:0000:0042",
            "network unavailable",
        ),
    ),
    (
        "dns --aaaa wrong.test 10.0.2.2 18082\r",
        Reply::Nic("dns invalid response", "network unavailable"),
    ),
    (
        "dns --aaaa silent.test 10.0.2.2 18082\r",
        Reply::Nic("dns no response", "network unavailable"),
    ),
    (
        "dns --aaaa genos.test 10.0.2.2 18082\r",
        Reply::Nic(
            "dns AAAA 2001:0db8:0000:0000:0000:0000:0000:0042",
            "network unavailable",
        ),
    ),
    ("mem\r", Reply::Exact("consistent=yes")),
    (
        "write /MEMORY.STATUS invalid\r",
        Reply::Exact("file change denied; use /USER/FILE"),
    ),
    (
        "touch /USER/..\r",
        Reply::Exact("file change denied; use /USER/FILE"),
    ),
    ("run init hold\r", Reply::Prefix("job 1 started task=")),
    ("mem\r", Reply::Exact("consistent=yes")),
    ("ps\r", Reply::Prefix("job 1 task=")),
    ("kill 1\r", Reply::Exact("killed job 1")),
    ("wait 1\r", Reply::Exact("reaped job 1 killed status=137")),
    ("mem\r", Reply::Exact("consistent=yes")),
    (
        "write /USER/NORMAL.TXT NORMAL_BOOT_OK\r",
        Reply::Exact("file written"),
    ),
    ("cat /USER/NORMAL.TXT\r", Reply::Exact("NORMAL_BOOT_OK")),
    (
        "write '/USER/NORMAL.TXT' \"quoted  text\"\r",
        Reply::Exact("file written"),
    ),
    ("cat /USER/NORMAL.TXT\r", Reply::Exact("quoted  text")),
    (
        "write /USER/NORMAL.TXT 'unterminated\r",
        Reply::Exact("malformed command quoting"),
    ),
    ("cat /USER/NORMAL.TXT\r", Reply::Exact("quoted  text")),
    (
        "write /USER/NORMAL.TXT NORMAL_BOOT_OK\r",
        Reply::Exact("file written"),
    ),
    ("pwd\r", Reply::Exact("/")),
    ("cd /USER\r", Reply::Exact("/USER")),
    ("mkdir C2\r", Reply::Exact("directory created")),
    ("cd C2\r", Reply::Exact("/USER/C2")),
    ("pwd\r", Reply::Exact("/USER/C2")),
    (
        "write NOTE.TXT \"relative  text\"\r",
        Reply::Exact("file written"),
    ),
    ("append ./NOTE.TXT \\ end\r", Reply::Exact("file appended")),
    ("cat NOTE.TXT\r", Reply::Exact("relative  text end")),
    ("stat NOTE.TXT\r", Reply::Exact("NOTE.TXT file 18 B")),
    ("ls\r", Reply::Exact("NOTE.TXT  18 B")),
    ("cp NOTE.TXT COPY\r", Reply::Exact("file tool saved")),
    ("cat COPY\r", Reply::Exact("relative  text end")),
    ("write OLD keep\r", Reply::Exact("file written")),
    ("mv COPY OLD\r", Reply::Exact("file tool saved")),
    ("cat COPY\r", Reply::Exact("file unavailable")),
    ("cat OLD\r", Reply::Exact("relative  text end")),
    ("edit OLD 1 replaced\r", Reply::Exact("file tool saved")),
    ("cat OLD\r", Reply::Exact("replaced")),
    ("addline OLD second\r", Reply::Exact("file tool saved")),
    ("cat OLD\r", Reply::Lines(&["replaced", "second"])),
    ("delline OLD 1\r", Reply::Exact("file tool saved")),
    ("cat OLD\r", Reply::Exact("second")),
    (
        "edit OLD 2 lost\r",
        Reply::Exact("file tool failed; unchanged or storage quarantined"),
    ),
    (
        "cp MISSING/../NOTE.TXT OLD\r",
        Reply::Exact("file tool failed; unchanged or storage quarantined"),
    ),
    (
        "mv OLD /README.TXT\r",
        Reply::Exact("file tool failed; unchanged or storage quarantined"),
    ),
    (
        "edit OLD 0 lost\r",
        Reply::Exact("unknown userspace command"),
    ),
    ("cp OLD\r", Reply::Exact("unknown userspace command")),
    ("cat OLD\r", Reply::Exact("second")),
    ("cat NOTE.TXT\r", Reply::Exact("relative  text end")),
    ("edit OLD 1 \"\"\r", Reply::Exact("file tool saved")),
    ("addline OLD reused\r", Reply::Exact("file tool saved")),
    ("cat OLD\r", Reply::Exact("reused")),
    ("rm OLD\r", Reply::Exact("path removed")),
    ("touch EMPTY\r", Reply::Exact("file touched")),
    ("rm EMPTY\r", Reply::Exact("path removed")),
    ("cd NOTE.TXT\r", Reply::Exact("directory unavailable")),
    ("pwd\r", Reply::Exact("/USER/C2")),
    ("cd \"\"\r", Reply::Exact("directory unavailable")),
    ("cd MISSING\r", Reply::Exact("directory unavailable")),
    (
        "cat NOTE.TXT/../NOTE.TXT\r",
        Reply::Exact("file unavailable"),
    ),
    (
        "cat MISSING/../NOTE.TXT\r",
        Reply::Exact("file unavailable"),
    ),
    ("cd ../../..\r", Reply::Exact("directory unavailable")),
    ("pwd\r", Reply::Exact("/USER/C2")),
    (
        "write ../../../ESCAPE.TXT denied\r",
        Reply::Exact("file change denied; use /USER/FILE"),
    ),
    ("cd /..\r", Reply::Exact("directory unavailable")),
    ("cd /USER/../..\r", Reply::Exact("directory unavailable")),
    ("pwd\r", Reply::Exact("/USER/C2")),
    ("cd ..\r", Reply::Exact("/USER")),
    ("cat C2/NOTE.TXT\r", Reply::Exact("relative  text end")),
    ("cd C2\r", Reply::Exact("/USER/C2")),
    ("cd .\r", Reply::Exact("/USER/C2")),
    ("cd .\r", Reply::Exact("/USER/C2")),
    ("cd .\r", Reply::Exact("/USER/C2")),
    ("cd .\r", Reply::Exact("/USER/C2")),
    ("cd .\r", Reply::Exact("/USER/C2")),
    (
        "touch AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\r",
        Reply::Exact("file change denied; use /USER/FILE"),
    ),
    ("cat NOTE.TXT\r", Reply::Exact("relative  text end")),
    ("rm NOTE.TXT\r", Reply::Exact("path removed")),
    ("cd ..\r", Reply::Exact("/USER")),
    ("rm C2\r", Reply::Exact("path removed")),
    ("mkdir C2EMPTY\r", Reply::Exact("directory created")),
    ("cd C2EMPTY\r", Reply::Exact("/USER/C2EMPTY")),
    ("rm ../C2EMPTY\r", Reply::Exact("path removed")),
    (
        "touch STALE\r",
        Reply::Exact("file change denied; use /USER/FILE"),
    ),
    ("cd /\r", Reply::Exact("/")),
    (
        "cat /USER/C2EMPTY/STALE\r",
        Reply::Exact("file unavailable"),
    ),
    ("cd\r", Reply::Exact("/")),
    ("pwd\r", Reply::Exact("/")),
    ("exit 256\r", Reply::Exact("unknown userspace command")),
    ("run init hold\r", Reply::Prefix("job 2 started task=")),
    ("cd /USER\r", Reply::Exact("/USER")),
    (
        "exit 1\r",
        Reply::Exact("GenOS shell - type help to list commands."),
    ),
    (
        "echo restarted shell ready\r",
        Reply::Exact("restarted shell ready"),
    ),
    ("pwd\r", Reply::Exact("/")),
    ("ps\r", Reply::Exact("no jobs")),
    ("mem\r", Reply::Exact("consistent=yes")),
    ("cat /USER/NORMAL.TXT\r", Reply::Exact("NORMAL_BOOT_OK")),
    ("run init hold\r", Reply::Prefix("job 1 started task=")),
    ("kill 1\r", Reply::Exact("killed job 1")),
    ("wait 1\r", Reply::Exact("reaped job 1 killed status=137")),
    (
        "exit\r",
        Reply::Exact("GenOS shell - type help to list commands."),
    ),
    (
        "echo fresh session ready\r",
        Reply::Exact("fresh session ready"),
    ),
    ("run init hold\r", Reply::Prefix("job 1 started task=")),
    ("wait 1\r", Reply::Exact("job still running")),
    ("run init hold\r", Reply::Prefix("job 2 started task=")),
    ("run init hold\r", Reply::Prefix("job 3 started task=")),
    ("run init hold\r", Reply::Prefix("job 4 started task=")),
    ("run init hold\r", Reply::Prefix("job 5 started task=")),
    ("run init hold\r", Reply::Prefix("job 6 started task=")),
    ("run init hold\r", Reply::Prefix("job 7 started task=")),
    ("run init hold\r", Reply::Prefix("job 8 started task=")),
    ("run init hold\r", Reply::Exact("job table full")),
    ("c2-named /README.TXT\r", Reply::Exact("job table full")),
    ("kill 1\r", Reply::Exact("killed job 1")),
    ("kill 2\r", Reply::Exact("killed job 2")),
    ("kill 3\r", Reply::Exact("killed job 3")),
    ("kill 4\r", Reply::Exact("killed job 4")),
    ("kill 5\r", Reply::Exact("killed job 5")),
    ("kill 6\r", Reply::Exact("killed job 6")),
    ("kill 7\r", Reply::Exact("killed job 7")),
    ("kill 8\r", Reply::Exact("killed job 8")),
    ("wait 1\r", Reply::Exact("reaped job 1 killed status=137")),
    ("wait 1\r", Reply::Exact("job not found")),
    ("wait 2\r", Reply::Exact("reaped job 2 killed status=137")),
    ("wait 3\r", Reply::Exact("reaped job 3 killed status=137")),
    ("wait 4\r", Reply::Exact("reaped job 4 killed status=137")),
    ("wait 5\r", Reply::Exact("reaped job 5 killed status=137")),
    ("wait 6\r", Reply::Exact("reaped job 6 killed status=137")),
    ("wait 7\r", Reply::Exact("reaped job 7 killed status=137")),
    ("wait 8\r", Reply::Exact("reaped job 8 killed status=137")),
    ("ps\r", Reply::Exact("no jobs")),
    ("run init\r", Reply::Prefix("job 9 started task=")),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 9\r", Reply::Exact("reaped job 9 exited status=0")),
    ("ps\r", Reply::Exact("no jobs")),
    (
        "write /USER/NATIVE.TXT 'one two'\r",
        Reply::Exact("file written"),
    ),
    ("head /USER/NATIVE.TXT\r", Reply::Exact("one two")),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 10\r", Reply::Exact("reaped job 10 exited status=0")),
    (
        "wc /USER/NATIVE.TXT\r",
        Reply::Exact("lines=0 words=2 bytes=7"),
    ),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 11\r", Reply::Exact("reaped job 11 exited status=0")),
    (
        "run hex /USER/NATIVE.TXT\r",
        Reply::Exact("00000000: 6f 6e 65 20 74 77 6f"),
    ),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 12\r", Reply::Exact("reaped job 12 exited status=0")),
    ("cd /USER\r", Reply::Exact("/USER")),
    ("wc NATIVE.TXT\r", Reply::Exact("lines=0 words=2 bytes=7")),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 13\r", Reply::Exact("reaped job 13 exited status=0")),
    ("cd /\r", Reply::Exact("/")),
    (
        "run badelf /README.TXT\r",
        Reply::Exact("program unavailable"),
    ),
    ("run badabi /README.TXT\r", Reply::Exact("unsupported ABI")),
    (
        "run missing /README.TXT\r",
        Reply::Exact("program unavailable"),
    ),
    ("run wc /MISSING\r", Reply::Prefix("job 14 started task=")),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 14\r", Reply::Exact("reaped job 14 exited status=2")),
    (
        "head /README.TXT\r",
        Reply::Lines(&["Welcome to GenOS.", "This file lives in the V1 RAM disk."]),
    ),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 15\r", Reply::Exact("reaped job 15 exited status=0")),
    // C2-NAMED is installed by the image builder, absent from shell verbs.
    // Failed open/spawn requests must consume neither a job ID nor a handle.
    ("missing /README.TXT\r", Reply::Exact("program unavailable")),
    ("badelf /README.TXT\r", Reply::Exact("program unavailable")),
    ("badabi /README.TXT\r", Reply::Exact("unsupported ABI")),
    (
        "../c2-named /README.TXT\r",
        Reply::Exact("program unavailable"),
    ),
    (
        "abcdefghijklmnopq /README.TXT\r",
        Reply::Exact("program unavailable"),
    ),
    ("c2-named \"\"\r", Reply::Exact("process launch failed")),
    ("c2-named \"\"\r", Reply::Exact("process launch failed")),
    ("c2-named \"\"\r", Reply::Exact("process launch failed")),
    ("c2-named \"\"\r", Reply::Exact("process launch failed")),
    ("c2-named \"\"\r", Reply::Exact("process launch failed")),
    ("cd /USER\r", Reply::Exact("/USER")),
    (
        "'C2-NAMED' './NATIVE.TXT'\r",
        Reply::Exact("lines=0 words=2 bytes=7"),
    ),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 16\r", Reply::Exact("reaped job 16 exited status=0")),
    ("wait 16\r", Reply::Exact("job not found")),
    ("c2-named ../..\r", Reply::Prefix("job 17 started task=")),
    (
        "help\r",
        Reply::Exact("Use /USER/... for files; JOB is the number shown by run or ps."),
    ),
    ("wait 17\r", Reply::Exact("reaped job 17 exited status=2")),
    (
        "dns6 genos.test@fec00000000000000000000000000002:18082\r",
        Reply::Nic("dns6 20010db8000000000000000000000042", "dns6 unavailable"),
    ),
    (
        "waitfor 18 100\r",
        Reply::Nic(
            "reaped job 18 exited status=0",
            "reaped job 18 exited status=2",
        ),
    ),
    (
        "dns6 wrong.test@fec00000000000000000000000000002:18082\r",
        Reply::Exact("dns6 unavailable"),
    ),
    (
        "waitfor 19 100\r",
        Reply::Exact("reaped job 19 exited status=2"),
    ),
    (
        "dns6 silent.test@fec00000000000000000000000000002:18082\r",
        Reply::Exact("dns6 unavailable"),
    ),
    (
        "waitfor 20 100\r",
        Reply::Exact("reaped job 20 exited status=2"),
    ),
    (
        "dns6 a:genos.test@fec00000000000000000000000000002:18082\r",
        Reply::Nic("dns6 c000022a", "dns6 unavailable"),
    ),
    (
        "waitfor 21 100\r",
        Reply::Nic(
            "reaped job 21 exited status=0",
            "reaped job 21 exited status=2",
        ),
    ),
    ("cd /\r", Reply::Exact("/")),
    ("ps\r", Reply::Exact("no jobs")),
    ("mem\r", Reply::Exact("consistent=yes")),
    ("clear\r", Reply::Exact("\x1b[2J\x1b[H")),
    ("echo terminal ready\r", Reply::Exact("terminal ready")),
];

pub const DNS_PORT: u16 = 18082;

pub fn repeat_options(args: Vec<String>) -> Result<(usize, usize), String> {
    let jobs = match args.as_slice() {
        [] | [_] => 1,
        [_, flag, jobs] if flag == "--jobs" => jobs
            .parse::<usize>()
            .ok()
            .filter(|jobs| (1..=12).contains(jobs))
            .ok_or("repeat jobs must be an integer from 1 through 12")?,
        _ => return Err("usage: cargo xtask test-repeat [1..1000] [--jobs 1..12]".into()),
    };
    Ok((repetition_count(args.first().map(String::as_str))?, jobs))
}

fn repetition_count(value: Option<&str>) -> Result<usize, String> {
    let count = match value {
        None => 10,
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| "repeat count must be an integer from 1 through 1000")?,
    };
    if !(1..=1000).contains(&count) {
        return Err("repeat count must be an integer from 1 through 1000".into());
    }
    Ok(count)
}

#[derive(Default)]
pub struct Transcript {
    commands: Vec<String>,
    policy: bool,
    startup_step: usize,
    kernel_ready: bool,
    shell_ready: bool,
    step: usize,
    end_step: Option<usize>,
    command_seen: bool,
    reply_line: usize,
    network: bool,
    memory_baseline: Option<(u64, u64)>,
    memory_samples: usize,
    memory_seen: bool,
}

impl Transcript {
    pub fn new(network: bool) -> Self {
        Self {
            network,
            ..Self::default()
        }
    }

    pub fn with_dns_port(mut self, port: u16) -> Self {
        if port != DNS_PORT {
            let endpoint = format!("10.0.2.2 {port}");
            self.commands = STEPS
                .iter()
                .map(|(cmd, _)| {
                    cmd.replace("10.0.2.2 18082", &endpoint)
                        .replace("0002:18082", &format!("0002:{port}"))
                })
                .collect();
        }
        self
    }

    fn command(&self) -> &str {
        self.commands
            .get(self.step)
            .map_or(STEPS[self.step].0, String::as_str)
    }

    /// Focused execution of the same diagnostics assertions. The full normal
    /// workflow remains mandatory in `xtask test`; no assertion is removed.
    pub fn diagnostics(network: bool) -> Self {
        let start = STEPS
            .iter()
            .position(|step| step.0 == "ping invalid\r")
            .unwrap();
        let end = STEPS
            .iter()
            .rposition(|step| step.0.starts_with("dns --aaaa "))
            .unwrap()
            + 1;
        Self {
            step: start,
            end_step: Some(end),
            ..Self::new(network)
        }
    }

    pub fn observe(&mut self, line: &str) -> Result<Option<&str>, String> {
        if FORBIDDEN.iter().any(|marker| line.contains(marker)) {
            return Err(format!("normal boot executed a validation proof: {line}"));
        }
        if [
            "_FAILED",
            "KERNEL PANIC",
            "EXCEPTION_FATAL_HALT",
            "EXCEPTION_TERMINAL",
            "RECOVERY_CONSOLE_READY",
        ]
        .iter()
        .any(|marker| line.contains(marker))
        {
            return Err(format!("normal boot reported a failure: {line}"));
        }
        if [
            "USER_INPUT_",
            "USER_CONSOLE_WRITE",
            "USER_FILE_OPEN_",
            "USER_HANDLE_",
        ]
        .iter()
        .any(|marker| line.contains(marker))
        {
            return Err(format!(
                "normal terminal leaked development tracing: {line}"
            ));
        }
        match line {
            "BOOT_MODE normal" => {
                if self.policy {
                    return Err("duplicate boot policy".into());
                }
                self.policy = true;
            }
            marker if crate::cpu_evidence::BOOT_SEQUENCE.contains(&marker) => {
                if !self.policy
                    || self.kernel_ready
                    || crate::cpu_evidence::BOOT_SEQUENCE.get(self.startup_step) != Some(&marker)
                {
                    return Err("missing, duplicate or out-of-order startup evidence".into());
                }
                self.startup_step += 1;
            }
            "GENOS_READY" => {
                if self.startup_step != crate::cpu_evidence::BOOT_SEQUENCE.len()
                    || self.kernel_ready
                {
                    return Err("invalid kernel readiness order".into());
                }
                self.kernel_ready = true;
            }
            "NORMAL_SHELL_READY" => {
                if !self.kernel_ready || self.shell_ready {
                    return Err("invalid shell readiness order".into());
                }
                self.shell_ready = true;
                return Ok(Some(self.command()));
            }
            _ => {}
        }
        if self.shell_ready && self.step < self.end_step.unwrap_or(STEPS.len()) {
            if line.strip_prefix("genos> ") == Some(self.command().trim_end_matches('\r')) {
                if self.command_seen {
                    return Err("duplicate command echo".into());
                }
                self.command_seen = true;
                return Ok(None);
            }
            if self.command_seen && STEPS[self.step].0 == "mem\r" {
                if line.starts_with("frames_total=") {
                    if self.memory_seen {
                        return Err("duplicate memory counters".into());
                    }
                    let fields: Vec<_> = line.split_whitespace().collect();
                    let count = |index: usize, prefix: &str| -> Option<u64> {
                        fields.get(index)?.strip_prefix(prefix)?.parse().ok()
                    };
                    let (Some(total), Some(live), Some(free)) = (
                        count(0, "frames_total="),
                        count(1, "live="),
                        count(2, "free="),
                    ) else {
                        return Err("malformed memory counters".into());
                    };
                    if fields.len() != 3 || live.checked_add(free) != Some(total) {
                        return Err("incoherent memory counters".into());
                    }
                    match (self.memory_samples, self.memory_baseline) {
                        (0, None) => self.memory_baseline = Some((total, live)),
                        (1, Some((expected_total, baseline)))
                            if total == expected_total && live > baseline => {}
                        (2.., Some((expected_total, baseline)))
                            if total == expected_total && live == baseline => {}
                        _ => {
                            return Err(
                                "process lifecycle did not preserve allocator baseline".into()
                            )
                        }
                    }
                    self.memory_seen = true;
                }
                if STEPS[self.step].1.matches(line, self.network) && !self.memory_seen {
                    return Err("missing memory counters before consistency result".into());
                }
            }
            // A native reply may arrive while the terminal is showing a
            // fresh prompt. Accept only its exact clear-line sequence.
            let line = if self.command().starts_with("dns6 ") {
                line.strip_prefix("genos> \r\x1b[2K").unwrap_or(line)
            } else {
                line
            };
            let matched = if self.command_seen {
                if let Reply::Lines(lines) = STEPS[self.step].1 {
                    if lines.get(self.reply_line) == Some(&line) {
                        self.reply_line += 1;
                    }
                    self.reply_line == lines.len()
                } else {
                    STEPS[self.step].1.matches(line, self.network)
                }
            } else {
                false
            };
            if matched {
                if STEPS[self.step].0 == "mem\r" {
                    self.memory_samples += 1;
                    self.memory_seen = false;
                }
                self.command_seen = false;
                self.reply_line = 0;
                self.step += 1;
                return Ok(
                    (self.step < self.end_step.unwrap_or(STEPS.len())).then(|| self.command())
                );
            }
        }
        Ok(None)
    }
    pub fn complete(&self) -> bool {
        self.shell_ready && self.step == self.end_step.unwrap_or(STEPS.len())
    }
    pub fn step(&self) -> usize {
        self.step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ready(network: bool) -> Transcript {
        let mut proof = Transcript::new(network);
        proof.observe("BOOT_MODE normal").unwrap();
        for marker in crate::cpu_evidence::BOOT_SEQUENCE {
            proof.observe(marker).unwrap();
        }
        proof.observe("GENOS_READY").unwrap();
        assert_eq!(
            proof.observe("NORMAL_SHELL_READY").unwrap(),
            Some(STEPS[0].0)
        );
        proof
    }

    fn feed_prefix(proof: &mut Transcript, response: &Reply) {
        if let Reply::Lines(lines) = response {
            for line in &lines[..lines.len() - 1] {
                assert_eq!(proof.observe(line).unwrap(), None);
            }
        }
    }

    fn feed_memory(proof: &mut Transcript, command: &str) {
        if command == "mem\r" {
            let live = if proof.memory_samples == 1 { 110 } else { 100 };
            proof
                .observe(&format!(
                    "frames_total=1000 live={live} free={}",
                    1000 - live
                ))
                .unwrap();
        }
    }

    #[test]
    fn default_transcript_still_requires_the_entire_normal_workflow() {
        let mut proof = Transcript::default();
        proof.observe("BOOT_MODE normal").unwrap();
        for marker in crate::cpu_evidence::BOOT_SEQUENCE {
            proof.observe(marker).unwrap();
        }
        proof.observe("GENOS_READY").unwrap();
        assert_eq!(
            proof.observe("NORMAL_SHELL_READY").unwrap(),
            Some(STEPS[0].0)
        );
        assert!(!proof.complete());
        assert_eq!(proof.end_step.unwrap_or(STEPS.len()), STEPS.len());
    }

    #[test]
    fn focused_diagnostics_reuse_every_network_assertion_and_stop_at_its_boundary() {
        for network in [false, true] {
            let mut proof = Transcript::diagnostics(network);
            let start = proof.step;
            let end = proof.end_step.unwrap();
            assert_eq!(end - start, 15);
            // The wire witness requires three answered questions of each type.
            for prefix in ["dns genos.test", "dns --aaaa genos.test"] {
                assert_eq!(
                    STEPS[start..end]
                        .iter()
                        .filter(|step| step.0.starts_with(prefix) && !step.0.contains("65536"))
                        .count(),
                    2
                );
            }
            proof.observe("BOOT_MODE normal").unwrap();
            for marker in crate::cpu_evidence::BOOT_SEQUENCE {
                proof.observe(marker).unwrap();
            }
            proof.observe("GENOS_READY").unwrap();
            assert_eq!(
                proof.observe("NORMAL_SHELL_READY").unwrap(),
                Some(STEPS[start].0)
            );
            for (index, (command, response)) in STEPS.iter().enumerate().take(end).skip(start) {
                assert_eq!(proof.observe(response.text(network)).unwrap(), None);
                assert_eq!(proof.step, index);
                proof
                    .observe(&format!("genos> {}", command.trim_end_matches('\r')))
                    .unwrap();
                let next = proof.observe(response.text(network)).unwrap();
                assert_eq!(next, (index + 1 < end).then(|| STEPS[index + 1].0));
            }
            assert!(proof.complete());
        }
    }

    #[test]
    fn multiline_application_output_requires_every_record_in_order() {
        let mut proof = ready(false);
        proof.step = STEPS
            .iter()
            .position(|step| matches!(step.1, Reply::Lines(_)))
            .unwrap();
        proof.command_seen = true;
        let Reply::Lines(lines) = STEPS[proof.step].1 else {
            unreachable!()
        };
        let before = proof.step;
        assert_eq!(proof.observe(lines[1]).unwrap(), None);
        assert_eq!(proof.step, before);
        assert_eq!(proof.observe(lines[0]).unwrap(), None);
        assert_eq!(proof.step, before);
        assert!(proof.observe(lines[1]).unwrap().is_some());
        assert_eq!(proof.step, before + 1);
    }

    #[test]
    fn stale_missing_or_leaked_memory_samples_are_rejected() {
        for (samples, record) in [
            (0, "frames_total=1000 live=100 free=901"),
            (1, "frames_total=1000 live=100 free=900"),
            (2, "frames_total=1000 live=101 free=899"),
            (3, "frames_total=1000 live=101 free=899"),
            (2, "consistent=yes"),
        ] {
            let mut proof = ready(false);
            proof.step = STEPS.iter().position(|step| step.0 == "mem\r").unwrap();
            proof.command_seen = true;
            proof.memory_samples = samples;
            proof.memory_baseline = (samples > 0).then_some((1000, 100));
            assert!(proof.observe(record).is_err(), "{record}");
        }
    }

    #[test]
    fn dns6_requires_exact_command_and_foreground_or_redrawn_response() {
        let mut proof = ready(true).with_dns_port(18083);
        proof.step = STEPS
            .iter()
            .position(|(cmd, _)| cmd.starts_with("dns6 genos"))
            .unwrap();
        assert!(proof.command().ends_with(":18083\r"));
        let cmd = format!("genos> {}", proof.command().trim_end());
        proof.observe(&cmd).unwrap();
        assert_eq!(
            proof
                .observe("old dns6 20010db8000000000000000000000042")
                .unwrap(),
            None
        );
        assert_eq!(
            proof
                .observe("genos> \r\x1b[2Kdns6 20010db8000000000000000000000042")
                .unwrap(),
            Some("waitfor 18 100\r")
        );
    }

    #[test]
    fn parallel_boot_witness_requires_the_assigned_endpoint() {
        let mut proof = ready(true).with_dns_port(18083);
        proof.step = STEPS
            .iter()
            .position(|(cmd, _)| *cmd == "dns genos.test 10.0.2.2 18082\r")
            .unwrap();
        assert_eq!(proof.command(), "dns genos.test 10.0.2.2 18083\r");
        proof
            .observe("genos> dns genos.test 10.0.2.2 18082")
            .unwrap();
        assert!(!proof.command_seen);
        proof
            .observe("genos> dns genos.test 10.0.2.2 18083")
            .unwrap();
        assert!(proof.command_seen);
    }

    #[test]
    fn parallel_repetition_is_opt_in_and_bounded() {
        let options =
            |args: &str| repeat_options(args.split_whitespace().map(String::from).collect());
        assert_eq!(options(""), Ok((10, 1)));
        assert_eq!(options("7"), Ok((7, 1)));
        assert_eq!(options("1000 --jobs 12"), Ok((1000, 12)));
        for invalid in [
            "1 --jobs 0",
            "1 --jobs 13",
            "1 --jobs",
            "1 2 3",
            "1 --jobs 2 3",
        ] {
            assert!(options(invalid).is_err());
        }
    }

    #[test]
    fn repetition_budget_is_explicit_and_bounded() {
        assert_eq!(repetition_count(None), Ok(10));
        for count in [1, 10, 1000] {
            assert_eq!(repetition_count(Some(&count.to_string())), Ok(count));
        }
        for count in ["0", "1001", "-1", "hello", "1.5", "184467440737095516160"] {
            assert!(repetition_count(Some(count)).is_err());
        }
    }

    #[test]
    fn visible_command_responses_drive_both_network_configurations() {
        for network in [false, true] {
            let mut proof = ready(network);
            for (index, (command, response)) in STEPS.iter().enumerate() {
                let echo = format!("genos> {}", command.trim_end_matches('\r'));
                assert_eq!(proof.observe(&echo).unwrap(), None);
                feed_memory(&mut proof, command);
                feed_prefix(&mut proof, response);
                assert_eq!(
                    proof.observe(response.text(network)).unwrap(),
                    STEPS.get(index + 1).map(|s| s.0)
                );
            }
            assert!(proof.complete());
        }
    }

    #[test]
    fn responses_require_their_own_echo_and_the_correct_result() {
        let mut proof = ready(false);
        for (index, (command, response)) in STEPS.iter().enumerate() {
            assert_eq!(proof.observe(response.text(false)).unwrap(), None);
            assert_eq!(proof.step(), index);
            let echo = format!("genos> {}", command.trim_end_matches('\r'));
            proof.observe(&echo).unwrap();
            feed_memory(&mut proof, command);
            feed_prefix(&mut proof, response);
            assert_eq!(proof.observe("unrelated or stale response").unwrap(), None);
            if matches!(response, Reply::Network | Reply::Nic(_, _)) {
                assert_eq!(proof.observe(response.text(true)).unwrap(), None);
            }
            proof.observe(response.text(false)).unwrap();
            assert_eq!(proof.step(), index + 1);
        }
        assert!(proof.complete());
    }

    #[test]
    fn missing_duplicate_or_embedded_readiness_never_passes() {
        let mut proof = Transcript::default();
        assert!(proof.observe("NORMAL_SHELL_READY").is_err());
        assert!(proof.observe("GENOS_READY").is_err());
        proof.observe("echo NORMAL_SHELL_READY").unwrap();
        assert!(!proof.complete());
        let mut proof = ready(false);
        assert!(proof.observe("NORMAL_SHELL_READY").is_err());
        assert!(proof.observe("BOOT_MODE normal").is_err());
        assert!(proof.observe("BOOT_MEMORY_MAP_VALIDATED").is_err());
        let mut missing_map = Transcript::default();
        missing_map.observe("BOOT_MODE normal").unwrap();
        assert!(missing_map.observe("GENOS_READY").is_err());
        assert!(Transcript::default()
            .observe("BOOT_MEMORY_MAP_VALIDATED")
            .is_err());
    }

    #[test]
    fn every_architecture_marker_is_required_once_in_startup_order() {
        let sequence = crate::cpu_evidence::BOOT_SEQUENCE;
        let rejected = |records: Vec<&str>| {
            let mut proof = Transcript::default();
            proof.observe("BOOT_MODE normal").unwrap();
            records
                .into_iter()
                .chain(["GENOS_READY"])
                .any(|line| proof.observe(line).is_err())
        };
        for index in 0..sequence.len() {
            let mut missing = sequence.to_vec();
            missing.remove(index);
            assert!(rejected(missing));
            let mut duplicate = sequence.to_vec();
            duplicate.insert(index, sequence[index]);
            assert!(rejected(duplicate));
            let mut embedded = sequence.to_vec();
            embedded[index] = "noise boot marker";
            assert!(rejected(embedded));
            if index + 1 < sequence.len() {
                let mut swapped = sequence.to_vec();
                swapped.swap(index, index + 1);
                assert!(rejected(swapped));
            }
        }
    }

    #[test]
    fn a_duplicated_command_echo_is_not_accepted_as_fresh_input() {
        let mut proof = ready(false);
        proof.observe("genos> help").unwrap();
        assert!(proof.observe("genos> help").is_err());
    }

    #[test]
    fn failure_proof_and_debug_trace_output_are_rejected() {
        for marker in FORBIDDEN.iter().copied().chain([
            "KERNEL PANIC",
            "EXCEPTION_FATAL_HALT",
            "EXCEPTION_TERMINAL kind=nested vector=0x000000000000000e",
            "EXCEPTION_TERMINAL_HALT",
            "RECOVERY_CONSOLE_READY",
            "USER_INPUT_BLOCK pid=4",
            "USER_CONSOLE_WRITE pid=4 text=hello",
            "USER_HANDLE_READ_OK",
        ]) {
            assert!(ready(false).observe(marker).is_err(), "{marker}");
        }
    }
}

/// A per-launch serial round trip prevents an old successful transcript from
/// qualifying a new run. This detects stale evidence, not a malicious guest.
pub struct Freshness {
    token: String,
    command: String,
    issued: bool,
    echoed: bool,
    complete: bool,
}

impl Freshness {
    pub fn new(run_id: &str) -> Result<Self, String> {
        if run_id.is_empty() || run_id.len() > 32 || !run_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err("run identity must contain 1–32 ASCII digits".into());
        }
        let token = format!("GENOS_RUN_{run_id}");
        Ok(Self {
            command: format!("echo {token}\r"),
            token,
            issued: false,
            echoed: false,
            complete: false,
        })
    }

    pub fn issue(&mut self) -> Result<&str, String> {
        if self.issued {
            return Err("freshness challenge issued twice".into());
        }
        self.issued = true;
        Ok(&self.command)
    }

    pub fn observe(&mut self, line: &str) -> Result<(), String> {
        if !line.contains("GENOS_RUN_") {
            return Ok(());
        }
        if !self.issued || self.complete {
            return Err("wrong-phase or duplicate freshness evidence".into());
        }
        if line == format!("genos> {}", self.command.trim_end_matches('\r')) {
            if self.echoed {
                return Err("duplicate freshness command echo".into());
            }
            self.echoed = true;
        } else if line == self.token && self.echoed {
            self.complete = true;
        } else {
            return Err("stale, embedded or out-of-order freshness evidence".into());
        }
        Ok(())
    }

    pub fn complete(&self) -> bool {
        self.complete
    }
}

#[cfg(test)]
mod freshness_tests {
    use super::Freshness;

    #[test]
    fn only_a_current_ordered_round_trip_can_complete() {
        let mut proof = Freshness::new("1234").unwrap();
        assert_eq!(proof.issue().unwrap(), "echo GENOS_RUN_1234\r");
        proof.observe("unrelated startup output").unwrap();
        assert!(!proof.complete());
        proof.observe("genos> echo GENOS_RUN_1234").unwrap();
        assert!(!proof.complete());
        proof.observe("GENOS_RUN_1234").unwrap();
        assert!(proof.complete());
        assert!(proof.observe("GENOS_RUN_1234").is_err());
    }

    #[test]
    fn stale_embedded_duplicate_omitted_and_wrong_phase_evidence_fail_closed() {
        let mut early = Freshness::new("2").unwrap();
        assert!(early.observe("genos> echo GENOS_RUN_2").is_err());
        for invalid in [
            "GENOS_RUN_2",
            "genos> echo GENOS_RUN_1",
            "noise GENOS_RUN_2",
        ] {
            let mut proof = Freshness::new("2").unwrap();
            proof.issue().unwrap();
            assert!(proof.observe(invalid).is_err(), "{invalid}");
            assert!(!proof.complete());
        }
        let mut duplicate = Freshness::new("2").unwrap();
        duplicate.issue().unwrap();
        duplicate.observe("genos> echo GENOS_RUN_2").unwrap();
        assert!(duplicate.observe("genos> echo GENOS_RUN_2").is_err());
        assert!(!duplicate.complete());
        assert!(duplicate.issue().is_err());
        for invalid in [
            "",
            "2\necho forged",
            "a",
            "123456789012345678901234567890123",
        ] {
            assert!(Freshness::new(invalid).is_err());
        }
    }
}
