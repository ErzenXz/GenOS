//! Native pipeline syscall adapter; all ABI copy-outs use the shell data page.
use super::{addr_of_mut, append, append_u64, runtime, DATA, LINE_CAPACITY};
use genos_shell::{pipeline, pipeline_run as runner};
use runner::{Backend, Error, State};

const STATUS: &[u8] = static_text!(b"pipeline status=");

pub(super) struct Native {
    pub(super) console: u64,
    pub(super) supervisor: u64,
}

fn count(value: u64, limit: usize) -> Result<usize, Error> {
    if value <= limit as u64 {
        Ok(value as usize)
    } else {
        Err(Error::Failed)
    }
}

fn stream_error(error: runtime::StreamError) -> Error {
    match error {
        runtime::StreamError::WouldBlock => Error::Pending,
        runtime::StreamError::BrokenPeer => Error::BrokenPeer,
        _ => Error::Failed,
    }
}

impl Backend for Native {
    fn pair(&mut self) -> Result<(u64, u64), Error> {
        runtime::stream_create()
            .map(|pair| (pair.reader, pair.writer))
            .map_err(stream_error)
    }

    fn spawn(&mut self, command: &[u8], reader: u64, writer: u64) -> Result<u64, Error> {
        let worker = matches!(
            command,
            b"cat" | b"slow" | b"take" | b"gen" | b"hold" | b"fault" | b"die"
        );
        #[cfg(not(feature = "validation-boot"))]
        let worker =
            worker || matches!(command, b"upper" | b"lower") || command.starts_with(b"match ");
        let executable = runtime::executable_open(if worker { b"pipe" } else { command });
        if super::handle_error(executable) {
            return Err(Error::Failed);
        }
        let child = runtime::pipeline_spawn(self.supervisor, executable, command, reader, writer);
        let closed = runtime::close_handle(executable) == 0;
        if super::handle_error(child) {
            Err(Error::Failed)
        } else if !closed {
            self.kill(child);
            let _ = self.reap(child);
            Err(Error::Failed)
        } else {
            Ok(child)
        }
    }

    fn close(&mut self, handle: u64) -> bool {
        runtime::close_handle(handle) == 0
    }

    fn read(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, Error> {
        runtime::stream_read(handle, output).map_err(stream_error)
    }

    fn write(&mut self, handle: u64, input: &[u8]) -> Result<usize, Error> {
        runtime::stream_write(handle, input).map_err(stream_error)
    }

    fn open(&mut self, path: &[u8], output: bool, append: bool) -> Result<u64, Error> {
        let handle = if output {
            runtime::open_file_with_rights(
                path,
                runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE,
            )
        } else {
            runtime::open_file(path)
        };
        if super::handle_error(handle) {
            return Err(Error::Failed);
        }
        if output
            && !(if append {
                super::advance_to_end(handle)
            } else {
                runtime::truncate_handle(handle) == 0
            })
        {
            let _ = runtime::close_handle(handle);
            return Err(Error::Failed);
        }
        Ok(handle)
    }

    fn file_read(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, Error> {
        // SAFETY: the single shell thread exclusively owns this mapped ABI data
        // field for the synchronous copy-out; the reference does not escape.
        let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
        let capacity = output.len().min(buffer.len());
        let n = count(
            runtime::read_handle(handle, &mut buffer[..capacity]),
            capacity,
        )?;
        output[..n].copy_from_slice(&buffer[..n]);
        Ok(n)
    }

    fn output(&mut self, file: u64, bytes: &mut [u8]) -> Result<usize, Error> {
        if file != 0 {
            return count(runtime::write_handle(file, bytes), bytes.len());
        }
        for byte in bytes.iter_mut() {
            if !(b' '..=b'~').contains(byte) {
                *byte = b'.';
            }
        }
        count(
            runtime::console_write(self.console, bytes, runtime::CONSOLE_LINE_OUTPUT),
            bytes.len(),
        )
    }

    fn state(&mut self, child: u64) -> Result<State, Error> {
        // SAFETY: exclusive shell-thread ownership of the mapped status field;
        // the synchronous syscall finishes before reading it or returning.
        let status = unsafe { &mut *addr_of_mut!(DATA.process_status) };
        if runtime::process_status(child, status) != super::process_status_size() {
            return Err(Error::Failed);
        }
        Ok(match status.state {
            runtime::PROCESS_EXITED | runtime::PROCESS_FAULTED | runtime::PROCESS_KILLED => {
                State::Done(status.exit_code as u8)
            }
            runtime::PROCESS_WAITING => State::Parked,
            runtime::PROCESS_SLEEPING => State::Sleeping,
            _ => State::Running,
        })
    }

    fn reap(&mut self, child: u64) -> Result<u8, Error> {
        // SAFETY: exclusive synchronous access to this process's mapped data.
        let status = unsafe { &mut *addr_of_mut!(DATA.process_status) };
        if runtime::process_reap(child, status) == super::process_status_size() {
            Ok(status.exit_code as u8)
        } else {
            Err(Error::Failed)
        }
    }

    fn kill(&mut self, child: u64) {
        let _ = runtime::process_kill(child);
    }

    fn suspend(&mut self, child: u64, paused: bool) -> bool {
        matches!(
            runtime::process_pause(child, paused),
            0 | runtime::ERROR_UNAVAILABLE
        )
    }
    fn delegate(&mut self, child: u64) -> bool {
        matches!(
            runtime::console_mode(self.console, runtime::CONSOLE_MODE_DELEGATE, child),
            0 | runtime::ERROR_UNAVAILABLE
        )
    }

    fn cancel(&mut self, child: u64) -> bool {
        runtime::stream_cancel(child).is_ok()
    }

    fn interrupt(&mut self) -> bool {
        let _ = runtime::console_write(
            self.console,
            static_text!(b"pipeline parked"),
            runtime::CONSOLE_LINE_STATUS,
        );
        false
    }

    fn poll_interrupt(&mut self) -> Result<bool, Error> {
        match runtime::console_interrupt(self.console, runtime::CONSOLE_INTERRUPT_TAKE) {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Failed),
        }
    }

    fn pause(&mut self) {
        runtime::sleep(1);
    }

    fn peer_parked(&mut self) {
        let _ = runtime::console_write(
            self.console,
            static_text!(b"pipeline peer parked"),
            runtime::CONSOLE_LINE_STATUS,
        );
    }
}

fn number(console: u64, prefix: &[u8], number: usize) {
    super::write_job_result(console, prefix, number as u64, runtime::CONSOLE_LINE_STATUS);
}

#[inline(never)]
pub(super) fn execute(
    console: u64,
    supervisor: u64,
    line: &[u8],
    #[cfg(not(feature = "validation-boot"))] background: &mut runner::Table<'_, Native>,
) {
    let report = match pipeline::parse(line) {
        #[cfg(not(feature = "validation-boot"))]
        Ok(plan) if !background.fits(&plan) => {
            number(console, STATUS, 2);
            return;
        }
        Ok(plan)
            if runtime::check_compatibility(
                runtime::ABI_VERSION,
                runtime::IMAGE_LAYOUT_VERSION,
                runtime::FEATURE_STREAMS
                    | runtime::FEATURE_PIPELINES
                    | runtime::FEATURE_CONSOLE_INTERRUPT
                    | if cfg!(feature = "validation-boot") {
                        0
                    } else {
                        runtime::FEATURE_FOREGROUND
                    },
            ) == 0
                && runtime::console_interrupt(console, runtime::CONSOLE_INTERRUPT_ARM) == 0 =>
        {
            let mut backend = Native {
                console,
                supervisor,
            };
            #[cfg(feature = "validation-boot")]
            let report = runner::run(&plan, &mut backend);
            #[cfg(not(feature = "validation-boot"))]
            let report = {
                let mut job = runner::Job::start(&plan, &mut backend);
                job.foreground();
                loop {
                    if let Some(report) = job.step() {
                        break report;
                    }
                    background.advance();
                    runtime::sleep(1);
                }
            };
            if runtime::console_interrupt(console, runtime::CONSOLE_INTERRUPT_DISARM) != 0 {
                runtime::exit(252);
            }
            report
        }
        _ => {
            number(console, STATUS, 125);
            return;
        }
    };
    display(console, report);
}

fn display(console: u64, report: runner::Report) {
    if let Some(stage) = report.failed_stage {
        number(
            console,
            static_text!(b"pipeline setup failed stage="),
            stage as usize,
        );
    }
    if let Some(waits) = report.canceled_waits {
        number(
            console,
            static_text!(b"pipeline canceled waits="),
            waits as usize,
        );
    }
    if report.failed_stage.is_none() && report.stages[0].is_some() {
        let mut output = [0; LINE_CAPACITY];
        let mut length = 0;
        append(&mut output, &mut length, static_text!(b"pipeline stages="));
        let mut separator: &[u8] = b"";
        for code in report.stages.iter().flatten() {
            append(&mut output, &mut length, separator);
            separator = b",";
            append_u64(&mut output, &mut length, *code as u64);
        }
        let _ = runtime::console_write(console, &output[..length], runtime::CONSOLE_LINE_STATUS);
    }
    number(console, STATUS, report.status as usize);
}

#[cfg(not(feature = "validation-boot"))]
#[inline(never)]
pub(super) fn control(
    console: u64,
    line: &[u8],
    background: &mut runner::Table<'_, Native>,
) -> bool {
    use runner::LaunchError;
    let line = pipeline::trim(line);
    let split = line.iter().position(|&b| b == b' ').unwrap_or(line.len());
    let (verb, args) = line.split_at(split);
    let args = pipeline::trim(args);
    let error = |message: &[u8]| {
        let _ = runtime::console_write(console, message, runtime::CONSOLE_LINE_ERROR);
    };
    match verb {
        b"bg" => {
            let Ok(plan) = pipeline::parse(args) else {
                error(b"usage: bg PIPELINE > FILE");
                return true;
            };
            let required = runtime::FEATURE_STREAMS
                | runtime::FEATURE_PIPELINES
                | runtime::FEATURE_CONSOLE_INTERRUPT
                | runtime::FEATURE_TIMED_INPUT
                | runtime::FEATURE_FOREGROUND
                | runtime::FEATURE_PROCESS_PAUSE;
            if runtime::check_compatibility(
                runtime::ABI_VERSION,
                runtime::IMAGE_LAYOUT_VERSION,
                required,
            ) != 0
            {
                error(b"background pipelines unavailable");
                return true;
            }
            match background.launch(&plan) {
                Ok(id) => number(console, b"started pipeline ", id as usize),
                Err(LaunchError::Busy) => error(b"pipeline slot full; use jobs then fg or cancel"),
                Err(LaunchError::RedirectRequired) => error(b"usage: bg PIPELINE > FILE"),
                Err(LaunchError::Exhausted) => error(b"pipeline resources unavailable"),
                Err(LaunchError::Failed(report)) => display(console, report),
            }
        }
        b"jobs" if args.is_empty() => {
            let mut any = false;
            for (id, report, paused) in background.records() {
                any = true;
                if let Some(report) = report {
                    number(console, b"finished pipeline ", id as usize);
                    display(console, *report);
                } else {
                    number(
                        console,
                        if paused {
                            b"paused pipeline "
                        } else {
                            b"running pipeline "
                        },
                        id as usize,
                    );
                }
            }
            if !any {
                let _ =
                    runtime::console_write(console, b"no pipelines", runtime::CONSOLE_LINE_STATUS);
            }
        }
        b"waitfor" | b"pause" | b"resume" | b"stop" => {
            use super::Action;
            let pipeline = args.strip_prefix(b"%");
            let target = pipeline.unwrap_or(args);
            let (id, action) = if verb == b"waitfor" {
                let Some((id, ticks)) = super::parser::wait_budget(target) else {
                    error(b"usage: waitfor JOB TICKS (0..1000)");
                    return true;
                };
                (id, Action::WaitFor(ticks))
            } else {
                let Some(id) = super::parse_u64(target) else {
                    error(b"job id required");
                    return true;
                };
                (
                    id,
                    match verb {
                        b"pause" => Action::Pause,
                        b"resume" => Action::Resume,
                        _ => Action::Stop,
                    },
                )
            };
            if pipeline.is_none() {
                super::process_control(console, id, action, Some(background));
            } else {
                apply(console, background, id, action);
            }
        }
        b"fg" | b"cancel" => {
            let id = super::parse_u64(args).unwrap_or(0);
            let Some(live) = background.live(id) else {
                error(b"unknown pipeline; use jobs");
                return true;
            };
            let arm = verb == b"fg" && live;
            if arm && runtime::console_interrupt(console, runtime::CONSOLE_INTERRUPT_ARM) != 0 {
                error(b"foreground unavailable");
                return true;
            }
            let result = background.collect(id, verb == b"cancel");
            if arm && runtime::console_interrupt(console, runtime::CONSOLE_INTERRUPT_DISARM) != 0 {
                runtime::exit(252);
            }
            if let Some(report) = result {
                display(console, report);
            }
        }
        b"jobs" => error(b"usage: jobs"),
        _ => return false,
    }
    true
}

#[cfg(not(feature = "validation-boot"))]
#[inline(never)]
pub(super) fn apply(
    console: u64,
    background: &mut runner::Table<'_, Native>,
    id: u64,
    action: super::Action,
) {
    use super::Action;
    match action {
        Action::WaitFor(ticks) => match background.wait_for(id, ticks) {
            Ok(Some(report)) => return display(console, report),
            Ok(None) => return number(console, b"pending pipeline ", id as usize),
            Err(_) => {}
        },
        Action::Stop => {
            if let Some(report) = background.collect(id, true) {
                return display(console, report);
            }
        }
        _ => {
            if background.suspend(id, action == Action::Pause) {
                return number(
                    console,
                    if action == Action::Pause {
                        b"paused pipeline "
                    } else {
                        b"resumed pipeline "
                    },
                    id as usize,
                );
            }
        }
    }
    let _ = runtime::console_write(
        console,
        b"pipeline finished or unavailable",
        runtime::CONSOLE_LINE_ERROR,
    );
}
