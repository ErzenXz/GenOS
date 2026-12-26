use std::{
    env,
    ffi::OsStr,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{mpsc, Arc, Barrier},
    thread,
    time::{Duration, Instant},
};

mod cpu_evidence;
mod dns_fixture;
mod evidence_contract;
mod normal_boot;
mod programs;
mod recovery_boot;
mod recovery_failures;
mod reference_vm;
mod sdk;
mod storage_conversion;
#[cfg(feature = "growth-import")]
mod storage_import;
mod storage_manifest;
mod storage_selection;
mod storage_transfer;
mod tcp_owner_capture;
mod update;
#[cfg(test)]
mod update_fixtures;
mod validation_run;

const BUILD_DIR: &str = "build";
const IMAGE: &str = "build/genos.img";
const DATA_IMAGE: &str = "build/genos-data.img";
const TEST_DATA_IMAGE: &str = "build/genos-data-test.img";
const REPAIR_DATA_IMAGE: &str = "build/genos-data-repair-test.img";
const READ_ONLY_DATA_IMAGE: &str = "build/genos-data-read-only.img";
const FAILURE_DATA_IMAGE: &str = "build/genos-data-corrupt.img";
const INITRD: &str = "build/INITRD.GRD";
const USER_INIT: &str = "target/x86_64-unknown-none/userspace/genos-init";
const USER_SHELL: &str = "target/x86_64-unknown-none/userspace/genos-shell";
const DATA_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const PARTITION_START_LBA: usize = 64;
const PARTITION_TYPE_GENOS: u8 = 0x7f;
const PARTITION_TYPE_GENOS_READ_ONLY: u8 = 0x7e;
const SLOT_SECTORS: usize = 40;
const SLOT_BYTES: usize = SLOT_SECTORS * 512;
const SLOT_OFFSETS: [usize; 2] = [1, 1 + SLOT_SECTORS];
const SNAPSHOT_HEADER_BYTES: usize = 64;
const SNAPSHOT_CHECKSUM_OFFSET: usize = 20;

fn main() {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "build".to_string());
    let result = match command.as_str() {
        "update" => update::run(args.collect()),
        "build" => build(),
        "build-smp" => build_mode(BuildMode::Normal, Some("smp-park")),
        "test-smp" => run_tool("python3", ["tools/test_smp.py"]),
        "build-test" => build_validation(),
        "test-virtio" => test_virtio(),
        "build-memory-test" => build_mode(BuildMode::Validation, Some("memory-test-faults")),
        "qualify" => {
            let arguments: Vec<String> = args.collect();
            run_tool(
                "python3",
                std::iter::once("tools/qualify.py".to_string()).chain(arguments),
            )
        }
        "build-xstate-metadata" => build_mode(BuildMode::Validation, Some("xstate-metadata-test")),
        "build-release" => build_mode(BuildMode::Release, None),
        "build-perf" => build_mode(BuildMode::MeasuredRelease, None),
        "test-release" => test_normal_boots(),
        "test-diagnostics" => test_diagnostics(),
        "reference-check" => find_ovmf_code().and_then(|firmware| reference_vm::check(&firmware)),
        "test-reference" => test_reference(),
        "test-repeat" => normal_boot::repeat_options(args.collect())
            .and_then(|(count, jobs)| test_repeated_boots(count, jobs)),
        "run" => run(),
        "run-selected" => match args.next() {
            Some(path) if args.next().is_none() => run_selected(Path::new(&path)),
            _ => Err("usage: cargo xtask run-selected SELECTION".into()),
        },
        "select-data" => match (args.next(), args.next(), args.next()) {
            (Some(source), Some(candidate), Some(selection)) if args.next().is_none() => {
                storage_selection::select(
                    Path::new(&source),
                    Path::new(&candidate),
                    Path::new(&selection),
                )
            }
            _ => Err(
                "usage: cargo xtask select-data RETAINED_SOURCE READ_ONLY_CANDIDATE SELECTION"
                    .into(),
            ),
        },
        "manifest-data" | "verify-data-manifest" => match (args.next(), args.next()) {
            (Some(image), Some(manifest)) if args.next().is_none() => {
                if command == "manifest-data" {
                    storage_manifest::export(Path::new(&image), Path::new(&manifest))
                } else {
                    storage_manifest::verify(Path::new(&image), Path::new(&manifest))
                }
            }
            _ => Err(format!("usage: cargo xtask {command} IMAGE MANIFEST")),
        },
        #[cfg(feature = "growth-import")]
        "downgrade-data" => match (args.next(),args.next(),args.next()) {
            (Some(source),Some(candidate),Some(destination)) if args.next().is_none() =>
                storage_import::downgrade(Path::new(&source),Path::new(&candidate),Path::new(&destination)),
            _ => Err("usage: cargo run -p xtask --features growth-import -- downgrade-data SOURCE CANDIDATE NEW_V3_IMAGE".into()),
        },
        "migrate-data" | "verify-migrated-data" => match (args.next(), args.next()) {
            (Some(source), Some(candidate)) if args.next().is_none() => {
                #[cfg(feature = "growth-import")]
                {
                    if command == "migrate-data" {
                        storage_import::migrate(Path::new(&source), Path::new(&candidate))
                    } else {
                        storage_import::verify(Path::new(&source), Path::new(&candidate))
                    }
                }
                #[cfg(not(feature = "growth-import"))]
                {
                    let _ = (source, candidate);
                    Err("migration commands require --features growth-import".into())
                }
            }
            _ => Err(format!(
                "usage: cargo run -p xtask --features growth-import -- {command} SOURCE CANDIDATE"
            )),
        },
        "check-gfs2-downgrade" => match args.next() {
            Some(path) if args.next().is_none() => {
                storage_manifest::check_downgrade(Path::new(&path))
            }
            _ => Err("usage: cargo xtask check-gfs2-downgrade MANIFEST".into()),
        },
        "test" => test(),
        "test-network" => test_network(),
        "bench-network" => match args.next() {
            Some(count) if args.next().is_none() => count
                .parse::<usize>()
                .map_err(|_| "usage: cargo xtask bench-network 3..100".to_string())
                .and_then(|count| {
                    if (3..=100).contains(&count) {
                        test_network_samples(count, true)
                    } else {
                        Err("network sample count must be 3..100".into())
                    }
                }),
            _ => Err("usage: cargo xtask bench-network 3..100".into()),
        },
        "new-app" => match args.next() {
            Some(path) if args.next().is_none() => sdk::new_app(Path::new(&path)),
            _ => Err("usage: cargo xtask new-app PATH (a new directory)".to_string()),
        },
        "test-sdk" => test_sdk(),
        "test-memory" => test_memory(),
        "test-xstate-metadata" => test_xstate_metadata(),
        "test-protections" => test_protections(),
        "test-serial" => test_serial(),
        "test-recovery" => test_recovery(),
        "test-power" => test_power(),
        "test-session-recovery" => test_session_recovery(),
        "test-scripting" => test_scripting(),
        "test-pipelines" => test_pipelines(),
        "test-console-modes" => test_console_modes(),
        "test-console-workflow" => test_console_workflow(),
        "test-session-failures" => test_session_failures(),
        "test-recovery-transfer" => test_recovery_transfer(),
        "bench" => benchmark(),
        "inspect-data" => inspect_data_command(),
        "check-storage-corpus" => match args.next() {
            Some(path) if args.next().is_none() => check_storage_corpus(Path::new(&path)),
            _ => Err("usage: cargo xtask check-storage-corpus DIRECTORY".into()),
        },
        "repair-data" => repair_data_command(),
        "upgrade-gfs2" | "downgrade-gfs2" => match (args.next(), args.next()) {
            (Some(source), Some(destination)) if args.next().is_none() => {
                storage_conversion::convert(
                    Path::new(&source),
                    Path::new(&destination),
                    command == "upgrade-gfs2",
                )
            }
            _ => Err(format!(
                "usage: cargo xtask {command} SOURCE NEW_DESTINATION"
            )),
        },
        "backup-data" | "export-data" | "restore-data" => match (args.next(), args.next()) {
            (Some(source), Some(destination)) if args.next().is_none() => {
                storage_transfer::transfer(
                    Path::new(&source),
                    Path::new(&destination),
                    command == "restore-data",
                )
            }
            _ => Err(format!(
                "usage: cargo xtask {command} SOURCE NEW_DESTINATION"
            )),
        },
        "clean" => clean(),
        other => Err(format!("unknown xtask command: {other}")),
    };

    if let Err(error) = result {
        eprintln!("xtask: {error}");
        std::process::exit(1);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BuildMode {
    Normal,
    Validation,
    Release,
    MeasuredRelease,
}

impl BuildMode {
    fn kernel_path(self) -> &'static str {
        if matches!(self, Self::Release | Self::MeasuredRelease) {
            "target/x86_64-unknown-none/release/kernel"
        } else {
            "target/x86_64-unknown-none/debug/kernel"
        }
    }
    fn bootloader_path(self) -> &'static str {
        if matches!(self, Self::Release | Self::MeasuredRelease) {
            "target/x86_64-unknown-uefi/release/bootloader.efi"
        } else {
            "target/x86_64-unknown-uefi/debug/bootloader.efi"
        }
    }
}

fn build() -> Result<(), String> {
    build_mode(BuildMode::Normal, None)
}
fn build_validation() -> Result<(), String> {
    build_mode(BuildMode::Validation, None)
}

fn build_mode(mode: BuildMode, fault: Option<&str>) -> Result<(), String> {
    build_mode_for(mode, fault, true)
}

fn build_mode_for(mode: BuildMode, fault: Option<&str>, default_data: bool) -> Result<(), String> {
    if fault.is_some() && fault != Some("smp-park") && mode != BuildMode::Validation {
        return Err("fault injection requires validation boot".to_string());
    }
    fs::create_dir_all(BUILD_DIR).map_err(|e| e.to_string())?;
    let mut loader = vec![
        "build",
        "-p",
        "bootloader",
        "--target",
        "x86_64-unknown-uefi",
    ];
    if matches!(mode, BuildMode::Release | BuildMode::MeasuredRelease) {
        loader.push("--release");
    }
    if fault == Some("smp-park") {
        loader.extend(["--features", "smp-park"]);
    }
    cargo(loader)?;
    cargo([
        "build",
        "-p",
        "genos-init",
        "--profile",
        "userspace",
        "--target",
        "x86_64-unknown-none",
    ])?;
    let mut shell = vec![
        "build",
        "-p",
        "genos-shell",
        "--profile",
        "userspace",
        "--target",
        "x86_64-unknown-none",
    ];
    if mode == BuildMode::Validation {
        shell.extend(["--features", "validation-boot"]);
    }
    // The shell is a fixed-address ET_EXEC with nearby text/data. PIC keeps
    // references relative; the target core's kernel code model permits LTO.
    // Repeated sequences are outlined with the pinned compiler so the complete
    // validation shell retains the unchanged eight-page executable ceiling.
    // Constants use the admitted low R/NX image slot. The shell has no unwinder;
    // omit its frame pointers to keep combined diagnostics/pipelines in eight RX
    // pages. Kernel frame pointers and the large static model remain unchanged.
    let status = Command::new("cargo")
        .args(shell)
        .env("CARGO_ENCODED_RUSTFLAGS", "-C\x1fforce-frame-pointers=no\x1f-C\x1fno-redzone=yes\x1f-C\x1frelocation-model=pic\x1f-C\x1fcode-model=kernel\x1f-C\x1flink-arg=-no-pie\x1f-C\x1fllvm-args=-enable-machine-outliner=always\x1f-C\x1fllvm-args=-machine-outliner-reruns=3\x1f-C\x1fllvm-args=-enable-merge-functions\x1f-C\x1fllvm-args=-ir-outliner\x1f-C\x1fllvm-args=-tail-merge-size=1\x1f-C\x1fllvm-args=-tail-merge-threshold=1000")
        .env("CARGO_PROFILE_USERSPACE_LTO", "fat")
        .status()
        .map_err(|error| format!("failed to build shell: {error}"))?;
    if !status.success() {
        return Err(format!("shell build exited with {status}"));
    }
    let mut kernel = vec!["build", "-p", "kernel", "--target", "x86_64-unknown-none"];
    if matches!(mode, BuildMode::Release | BuildMode::MeasuredRelease) {
        kernel.push("--release");
    }
    let features = match fault {
        Some("network-test-faults") => "validation-boot,network-test-faults",
        Some("hvm-test") => "hvm-test",
        Some("memory-test-faults") => "validation-boot,memory-test-faults",
        Some("xstate-metadata-test") => "validation-boot,xstate-metadata-test",
        Some("smp-park") => "smp-park",
        Some(_) => return Err("unknown validation fault mode".to_string()),
        None => "validation-boot",
    };
    if mode == BuildMode::Validation || fault == Some("smp-park") {
        kernel.extend(["--features", features]);
    }
    if mode == BuildMode::MeasuredRelease {
        kernel.extend(["--features", "performance-metrics"]);
    }
    cargo(kernel)?;
    write_initrd(Path::new(INITRD))?;
    create_image_for(mode)?;
    if default_data {
        ensure_data_image()?;
    }
    fs::write(
        "build/image-mode.txt",
        format!(
            "{}\n{}\n{}\n",
            if fault == Some("smp-park") {
                "SmpPark".to_string()
            } else {
                format!("{mode:?}")
            },
            mode.kernel_path(),
            mode.bootloader_path()
        ),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn run() -> Result<(), String> {
    build_mode(BuildMode::Release, None)?;
    run_with_data(Path::new(DATA_IMAGE), false)
}

fn run_selected(selection: &Path) -> Result<(), String> {
    storage_selection::resolve(selection)?;
    build_mode_for(BuildMode::Release, None, false)?;
    // Revalidate after building, immediately before handing the disk to QEMU.
    let image = storage_selection::resolve(selection)?;
    run_with_data(&image, true)
}

fn run_with_data(data: &Path, read_only: bool) -> Result<(), String> {
    let firmware = find_ovmf_code()?;
    let mut command = reference_vm::command()?;
    command
        .arg("-drive")
        .arg(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            firmware.display()
        ))
        .arg("-drive")
        .arg(format!(
            "{},file={IMAGE}",
            reference_vm::profile()?.get("boot_drive")
        ))
        .arg("-device")
        .arg(reference_vm::profile()?.get("storage_controller"))
        .arg("-drive")
        .arg(format!(
            "if=none,id=genos-data,format=raw,cache=writeback,snapshot={},file={}",
            if read_only { "on" } else { "off" },
            data.to_str()
                .ok_or("data image path is not UTF-8")?
                .replace(',', ",,")
        ))
        .arg("-device")
        .arg(reference_vm::profile()?.get("storage_device"))
        .arg("-netdev")
        .arg(reference_vm::profile()?.get("network_backend"))
        .arg("-device")
        .arg(reference_vm::profile()?.get("network_device"))
        .arg("-nographic")
        .arg("-no-reboot");
    #[cfg(unix)]
    {
        // Preserve the launcher's PID so signals and supervising test cleanup
        // reach QEMU directly instead of leaving an orphaned child VM.
        use std::os::unix::process::CommandExt;
        Err(format!("failed to launch qemu: {}", command.exec()))
    }
    #[cfg(not(unix))]
    {
        let status = command.status().map_err(|error| error.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("qemu exited with {status}"))
        }
    }
}

fn test() -> Result<(), String> {
    run_tool("python3", ["tools/test_kernel_ownership.py"])?;
    run_tool("python3", ["tools/check_kernel_ownership.py"])?;
    run_tool("python3", ["tools/test_unsafe_review.py"])?;
    run_tool("python3", ["tools/check_unsafe_review.py"])?;
    run_tool(
        "python3",
        [
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_guarantees.py",
        ],
    )?;
    run_tool("python3", ["tools/check_guarantees.py"])?;
    for harness in [
        "test_syscall_budget_harness.py",
        "test_irq_device_harness.py",
        "test_retain_f5_evidence.py",
    ] {
        run_tool(
            "python3",
            ["-m", "unittest", "discover", "-s", "tools", "-p", harness],
        )?;
    }
    run_tool("python3", ["tools/retain_f5_evidence.py", "--verify"])?;
    run_tool("python3", ["tools/test_irq_device.py"])?;
    for case in ["normal", "exceeded"] {
        run_tool("python3", ["tools/test_syscall_budget.py", "--case", case])?;
    }
    cargo(["test", "-p", "genos_abi"])?;
    cargo(["test", "-p", "bootloader", "--lib"])?;
    cargo(["test", "-p", "kernel", "--lib"])?;
    run_tool("python3", ["tools/test_growth_provider.py"])?;
    cargo([
        "test",
        "-p",
        "kernel",
        "--lib",
        "--features",
        "growth-provider",
        "growth_provider",
    ])?;
    cargo(["test", "-p", "genos-shell", "--lib"])?;
    cargo(["test", "-p", "xtask"])?;
    cargo([
        "test",
        "-p",
        "xtask",
        "--features",
        "growth-import",
        "storage_import",
    ])?;
    cargo(["build", "-p", "xtask", "--features", "growth-import"])?;
    run_tool("python3", ["tools/test_storage_import.py"])?;
    run_tool(
        "python3",
        [
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_perf_*.py",
        ],
    )?;
    run_tool("python3", ["tools/test_storage_manifest.py"])?;
    build_validation()?;
    ensure_test_data_image(true)?;
    smoke_qemu()?;
    run_tool("python3", ["tools/test_storage_selection.py"])?;
    test_sdk()?;
    test_memory()?;
    test_protections()?;
    test_normal_boots()?;
    test_recovery()?;
    test_session_recovery()?;
    test_scripting()?;
    test_pipelines()?;
    test_console_modes()?;
    test_power()?;
    test_console_workflow()?;
    test_virtio()
}

fn test_virtio() -> Result<(), String> {
    run_tool("python3", ["tools/test_virtio_vm_harness.py"])?;
    build_mode_for(BuildMode::Validation, Some("hvm-test"), false)?;
    let firmware = find_ovmf_code()?;
    run_tool(
        "python3",
        [
            "tools/test_virtio_vm.py",
            "--firmware",
            firmware.to_str().ok_or("firmware path")?,
        ],
    )
}

fn test_power() -> Result<(), String> {
    for arguments in [
        vec![
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_power_harness.py",
        ],
        vec!["tools/test_power.py"],
    ] {
        let status = Command::new("python3")
            .args(arguments)
            .status()
            .map_err(|error| format!("failed to run power gate: {error}"))?;
        if !status.success() {
            return Err("power gate failed; see build/power-evidence/".into());
        }
    }
    Ok(())
}

fn test_console_workflow() -> Result<(), String> {
    for arguments in [
        vec![
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_console_workflow_harness.py",
        ],
        vec!["tools/test_console_workflow.py"],
    ] {
        let status = Command::new("python3")
            .args(arguments)
            .status()
            .map_err(|error| format!("failed to run console workflow gate: {error}"))?;
        if !status.success() {
            return Err(
                "console workflow gate failed; see build/console-workflow-evidence/".into(),
            );
        }
    }
    Ok(())
}

fn test_scripting() -> Result<(), String> {
    for arguments in [
        vec![
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_scripting_harness.py",
        ],
        vec!["tools/test_scripting.py"],
    ] {
        let status = Command::new("python3")
            .args(arguments)
            .status()
            .map_err(|error| format!("failed to run scripting gate: {error}"))?;
        if !status.success() {
            return Err("scripting gate failed; see build/scripting-evidence/".into());
        }
    }
    Ok(())
}

fn test_pipelines() -> Result<(), String> {
    for arguments in [
        vec![
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_pipelines_harness.py",
        ],
        vec!["tools/test_pipelines.py"],
    ] {
        let status = Command::new("python3")
            .args(arguments)
            .status()
            .map_err(|error| format!("failed to run pipeline gate: {error}"))?;
        if !status.success() {
            return Err("pipeline gate failed; see build/pipeline-evidence/".into());
        }
    }
    Ok(())
}

fn test_console_modes() -> Result<(), String> {
    for arguments in [
        vec![
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_console_modes_harness.py",
        ],
        vec!["tools/test_console_modes.py"],
    ] {
        let status = Command::new("python3")
            .args(arguments)
            .status()
            .map_err(|error| format!("failed to run console modes gate: {error}"))?;
        if !status.success() {
            return Err("console modes gate failed; see build/console-mode-evidence/".into());
        }
    }
    Ok(())
}

fn test_session_recovery() -> Result<(), String> {
    for arguments in [
        vec![
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_session_recovery_harness.py",
        ],
        vec!["tools/test_session_recovery.py"],
    ] {
        let status = Command::new("python3")
            .args(arguments)
            .status()
            .map_err(|error| format!("failed to run session recovery gate: {error}"))?;
        if !status.success() {
            return Err(
                "session recovery gate failed; see build/session-recovery-evidence/".into(),
            );
        }
    }
    Ok(())
}

fn test_serial() -> Result<(), String> {
    build_validation()?;
    ensure_test_data_image(false)?;
    smoke_serial_terminal_input()
}

fn verify_normal_binary(mode: BuildMode) -> Result<(), String> {
    let bytes = fs::read(mode.kernel_path()).map_err(|e| e.to_string())?;
    for marker in normal_boot::FORBIDDEN {
        if bytes
            .windows(marker.len())
            .any(|part| part == marker.as_bytes())
        {
            return Err(format!(
                "normal kernel retained validation marker: {marker}"
            ));
        }
    }
    Ok(())
}

fn test_reference() -> Result<(), String> {
    reference_vm::check(&find_ovmf_code()?)?;
    let commit = reference_vm::clean_source()?;
    test_normal_boots()?;
    if reference_vm::clean_source()? != commit {
        return Err("source commit changed during reference acceptance".into());
    }
    Ok(())
}

fn test_normal_boots() -> Result<(), String> {
    for mode in [BuildMode::Normal, BuildMode::Release] {
        build_mode(mode, None)?;
        verify_normal_binary(mode)?;
        smoke_normal_qemu(mode, None)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Repetition {
    ordinal: usize,
    lane: usize,
}

fn test_repeated_boots(count: usize, jobs: usize) -> Result<(), String> {
    build_mode(BuildMode::Release, None)?;
    verify_normal_binary(BuildMode::Release)?;
    for first in (1..=count).step_by(jobs) {
        // A lane owns its volume until the guest has exited. Join in ordinal
        // order so a failed boot cannot be obscured by later successes.
        thread::scope(|scope| -> Result<(), String> {
            let workers: Vec<_> = (first..(first + jobs).min(count + 1))
                .map(|ordinal| {
                    let run = Repetition {
                        ordinal,
                        lane: ordinal - first,
                    };
                    scope.spawn(move || smoke_normal_qemu(BuildMode::Release, Some(run)))
                })
                .collect();
            for (lane, worker) in workers.into_iter().enumerate() {
                let iteration = first + lane;
                worker
                    .join()
                    .map_err(|_| format!("boot {iteration} worker panicked"))??;
                report_normal_boot(&format!("repeat-{iteration:04}"));
                println!("NORMAL_BOOT_REPETITION_PROGRESS completed={iteration} requested={count}");
            }
            Ok(())
        })?;
    }
    println!("NORMAL_BOOT_REPETITION_OK completed={count} requested={count}");
    Ok(())
}

fn report_normal_boot(label: &str) {
    println!("{label} boot passed: no startup proofs; real uname, launch/status/kill/reap and persistent file I/O");
}

fn smoke_normal_qemu(mode: BuildMode, iteration: Option<Repetition>) -> Result<(), String> {
    smoke_interactive_qemu(mode, iteration, false, false)
}

fn test_diagnostics() -> Result<(), String> {
    for mode in [BuildMode::Normal, BuildMode::Release] {
        build_mode(mode, None)?;
        verify_normal_binary(mode)?;
        smoke_interactive_qemu(mode, None, false, true)?;
    }
    Ok(())
}

fn test_recovery() -> Result<(), String> {
    build_mode(BuildMode::Normal, None)?;
    verify_normal_binary(BuildMode::Normal)?;
    smoke_interactive_qemu(BuildMode::Normal, None, true, false)?;
    recovery_failures::run()?;
    test_recovery_transfer()
}

fn test_recovery_transfer() -> Result<(), String> {
    for arguments in [
        vec![
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_recovery_transfer_harness.py",
        ],
        vec!["tools/test_recovery_transfer.py"],
    ] {
        let status = Command::new("python3")
            .args(arguments)
            .status()
            .map_err(|error| error.to_string())?;
        if !status.success() {
            return Err("serial recovery transfer acceptance failed".into());
        }
    }
    Ok(())
}

fn test_session_failures() -> Result<(), String> {
    build_mode(BuildMode::Normal, None)?;
    verify_normal_binary(BuildMode::Normal)?;
    recovery_failures::run()
}

fn smoke_interactive_qemu(
    mode: BuildMode,
    iteration: Option<Repetition>,
    recovery: bool,
    diagnostics: bool,
) -> Result<(), String> {
    let base_label = if diagnostics {
        if mode == BuildMode::Release {
            "diagnostics-release"
        } else {
            "diagnostics-debug"
        }
    } else if recovery {
        "recovery"
    } else if mode == BuildMode::Release {
        "release"
    } else {
        "normal-debug"
    };
    let label = iteration.map_or_else(
        || base_label.to_string(),
        |run| format!("repeat-{:04}", run.ordinal),
    );
    let parent = Path::new("build/normal-evidence");
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let run_id = loop {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
            .to_string();
        match fs::create_dir(parent.join(&id)) {
            Ok(()) => break id,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    };
    let evidence = parent.join(&run_id).join(&label);
    fs::create_dir(&evidence).map_err(|e| e.to_string())?;
    let manifest_path = evidence.join("manifest.txt");
    let latest_manifest = format!("build/normal-{label}-manifest.txt");
    let mut manifest = format!("status=incomplete\nrun_id={run_id}\nmode={mode:?}\n");
    fs::write(&manifest_path, &manifest).map_err(|e| e.to_string())?;
    fs::write(&latest_manifest, &manifest).map_err(|e| e.to_string())?;
    // Reinitialize one disposable volume per lane for every fresh boot.
    let lane = iteration.map_or(0, |run| run.lane);
    let data_label = match iteration {
        None => base_label.to_string(),
        Some(_) if lane == 0 => "repeat".into(),
        Some(_) => format!("repeat-{lane}"),
    };
    let data_image = PathBuf::from(format!("build/genos-data-{data_label}-test.img"));
    write_partitioned_image(&data_image, false)?;
    let firmware = find_ovmf_code()?;
    let mut command = reference_vm::command()?;
    command
        .args([
            "-display",
            "none",
            "-monitor",
            "none",
            "-serial",
            "stdio",
            "-no-reboot",
        ])
        .arg("-drive")
        .arg(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            firmware.display()
        ))
        .arg("-drive")
        .arg(format!(
            "{},file={IMAGE}",
            reference_vm::profile()?.get("boot_drive")
        ))
        .args([
            "-device",
            reference_vm::profile()?.get("storage_controller"),
            "-drive",
        ])
        .arg(format!(
            "if=none,id=genos-data,format=raw,cache=writeback,file={}",
            data_image.display()
        ))
        .args(["-device", reference_vm::profile()?.get("storage_device")]);
    if mode == BuildMode::Release {
        command.args([
            "-netdev",
            reference_vm::profile()?.get("network_backend"),
            "-device",
            reference_vm::profile()?.get("network_device"),
        ]);
    } else {
        command.args(["-net", "none"]);
    }
    let dns_port = normal_boot::DNS_PORT + lane as u16;
    let dns6_fixture = if mode == BuildMode::Release && !diagnostics && !recovery {
        Some(dns_fixture::Fixture::start6(dns_port)?)
    } else {
        None
    };
    let dns_fixture = if mode == BuildMode::Release {
        Some(dns_fixture::Fixture::start(dns_port)?)
    } else {
        None
    };
    let environment = reference_vm::environment(&firmware)?;
    manifest.push_str(&environment.report);
    manifest.push_str(&format!(
        "commit={}\nworking_tree_status={:?}\nimage_sha256={}\ndata_image_initial_sha256={}\ncommand={command:?}\n",
        reference_vm::output("git", &["rev-parse", "HEAD"])?,
        reference_vm::output("git", &["status", "--porcelain"] )?,
        reference_vm::sha256(Path::new(IMAGE))?,
        reference_vm::sha256(&data_image)?,
    ));
    fs::write(&manifest_path, &manifest).map_err(|e| e.to_string())?;
    fs::write(&latest_manifest, &manifest).map_err(|e| e.to_string())?;
    let stderr = File::create(evidence.join("qemu.log")).map_err(|e| e.to_string())?;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr))
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut input = child.stdin.take().ok_or("missing normal-boot stdin")?;
    let stdout = child.stdout.take().ok_or("missing normal-boot stdout")?;
    let (sender, receiver) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let mut transcript = if diagnostics {
        normal_boot::Transcript::diagnostics(mode == BuildMode::Release)
    } else {
        normal_boot::Transcript::new(mode == BuildMode::Release).with_dns_port(dns_port)
    };
    let mut freshness = normal_boot::Freshness::new(&run_id)?;
    let mut challenge_sent = false;
    let mut recovery_transcript = recovery_boot::Transcript::default();
    let mut recovery_started = false;
    let mut settled_at = None;
    // Cross-architecture TCG and loaded CI hosts need the same 120-second
    // wall-clock budget as the other boot gates; evidence requirements are unchanged.
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut output = String::new();
    let mut passed = false;
    let mut failure = None;
    while Instant::now() < deadline {
        if let Ok(line) = receiver.recv_timeout(Duration::from_millis(100)) {
            output.push_str(&line);
            output.push('\n');
            let observed = if recovery_started {
                recovery_transcript.observe(&line)
            } else {
                transcript.observe(&line)
            };
            match observed {
                Err(error) => {
                    failure = Some(error);
                    break;
                }
                Ok(Some(command)) => {
                    if let Err(error) = input
                        .write_all(command.as_bytes())
                        .and_then(|()| input.flush())
                    {
                        failure = Some(format!("serial command write failed: {error}"));
                        break;
                    }
                }
                Ok(None) => {}
            }
            if let Err(error) = freshness.observe(&line) {
                failure = Some(error);
                break;
            }
            if transcript.complete() && !challenge_sent {
                let challenge = freshness.issue()?;
                if let Err(error) = input
                    .write_all(challenge.as_bytes())
                    .and_then(|()| input.flush())
                {
                    failure = Some(format!("freshness challenge write failed: {error}"));
                    break;
                }
                challenge_sent = true;
            }
            if freshness.complete() && recovery && !recovery_started {
                let command = recovery_transcript.start()?;
                if let Err(error) = input
                    .write_all(command.as_bytes())
                    .and_then(|()| input.flush())
                {
                    failure = Some(format!("recovery command write failed: {error}"));
                    break;
                }
                recovery_started = true;
            }
            if freshness.complete()
                && (!recovery || recovery_transcript.complete())
                && settled_at.is_none()
            {
                settled_at = Some(Instant::now() + Duration::from_millis(500));
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                failure = Some(format!("QEMU exited before stable completion: {status}"));
                break;
            }
            Err(error) => {
                failure = Some(format!("cannot query QEMU status: {error}"));
                break;
            }
            Ok(None) => {}
        }
        if settled_at.is_some_and(|deadline| Instant::now() >= deadline) {
            passed = true;
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    drop(input);
    let _ = reader.join();
    fs::write(evidence.join("serial.log"), &output).map_err(|e| e.to_string())?;
    fs::write(format!("build/serial-{label}.log"), &output).map_err(|e| e.to_string())?;
    fs::copy(
        evidence.join("qemu.log"),
        format!("build/normal-{label}-qemu.log"),
    )
    .map_err(|e| e.to_string())?;
    manifest.push_str(&format!(
        "serial_sha256={}\nqemu_log_sha256={}\n",
        reference_vm::sha256(&evidence.join("serial.log"))?,
        reference_vm::sha256(&evidence.join("qemu.log"))?
    ));
    if let Some(fixture) = dns6_fixture {
        match fixture.finish() {
            Ok(counts) if counts.a >= 1 && counts.aaaa >= 2 && counts.witnessed_udp6() => {
                manifest.push_str(&format!(
                    "dns6_fixture_a_replies={}\ndns6_fixture_aaaa_replies={}\n",
                    counts.a, counts.aaaa
                ));
            }
            result => {
                passed = false;
                failure = Some(format!("missing IPv6 DNS wire witness: {result:?}"));
            }
        }
    }
    if let Some(fixture) = dns_fixture {
        match fixture.finish() {
            Ok(counts) if counts.a >= 3 && counts.aaaa >= 3 => {
                manifest.push_str(&format!(
                "dns_fixture_replies={}\ndns_fixture_a_replies={}\ndns_fixture_aaaa_replies={}\n",
                counts.a + counts.aaaa, counts.a, counts.aaaa
            ))
            }
            result => {
                passed = false;
                failure = Some(format!("missing local DNS wire witness: {result:?}"));
            }
        }
    }
    let outcome = if passed { "passed" } else { "failed" };
    manifest = manifest.replacen("status=incomplete\n", &format!("status={outcome}\n"), 1);
    if !passed {
        manifest.push_str(&format!(
            "failure={:?}\n",
            failure.as_deref().unwrap_or("timeout")
        ));
    }
    fs::write(&manifest_path, &manifest).map_err(|e| e.to_string())?;
    fs::write(&latest_manifest, &manifest).map_err(|e| e.to_string())?;
    if !passed {
        return Err(format!(
            "{label} interactive boot failed at step {}: {}; evidence: {}; serial:\n{output}",
            transcript.step(),
            failure.as_deref().unwrap_or("timeout"),
            evidence.display()
        ));
    }
    if diagnostics {
        println!("{label} boot passed: bounded DNS/ICMP diagnostics and fresh serial challenge");
    } else if iteration.is_none() {
        report_normal_boot(&label);
    }
    Ok(())
}

fn test_protections() -> Result<(), String> {
    run_tool(
        "python3",
        [
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_cpu_backend.py",
        ],
    )?;
    // Existing build-and-boot CI runs this entry point and retains serial*.log.
    // Expand the suite here without changing workflow definitions or grants.
    let host_status = Command::new("python3")
        .args([
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools",
            "-p",
            "test_exception_harness.py",
        ])
        .status()
        .map_err(|e| format!("failed to run protection harness tests: {e}"))?;
    if !host_status.success() {
        return Err("protection harness tests failed".to_string());
    }
    let mut manifests = String::new();
    let mut probes = 0;
    for (mode, fault) in [
        ("user", "nx-data"),
        ("user", "nx-stack"),
        ("user", "nx-heap"),
        ("user", "heap-unmapped"),
        ("user", "user-text-write"),
        ("user", "user-guard"),
        ("kernel", "wp"),
        ("kernel", "kernel-text"),
        ("kernel", "smep"),
        ("kernel", "smap"),
        ("kernel", "alias-rx"),
        ("kernel", "alias-ro"),
        ("kernel", "direct-nx"),
        ("kernel", "failed-protect"),
        ("kernel", "idt-nx"),
        ("kernel", "shared-access"),
        ("kernel", "acpi-nx"),
        ("kernel", "apic-nx"),
        ("kernel", "bootinfo-nx"),
        ("kernel", "bss-nx"),
        ("kernel", "data-nx"),
        ("kernel", "guard-boot-lower"),
        ("kernel", "guard-boot-upper"),
        ("kernel", "guard-debug-lower"),
        ("kernel", "guard-debug-upper"),
        ("kernel", "guard-double-fault-lower"),
        ("kernel", "guard-double-fault-upper"),
        ("kernel", "guard-irq-lower"),
        ("kernel", "guard-irq-upper"),
        ("kernel", "guard-machine-check-lower"),
        ("kernel", "guard-machine-check-upper"),
        ("kernel", "guard-nmi-lower"),
        ("kernel", "guard-nmi-upper"),
        ("kernel", "guard-privilege-lower"),
        ("kernel", "guard-privilege-upper"),
        ("kernel", "huge-nx"),
        ("kernel", "initrd-nx"),
        ("kernel", "loader-nx"),
        ("kernel", "reserved-nx"),
        ("kernel", "rodata-nx"),
        ("kernel", "rodata-write"),
        ("kernel", "stack-boot-nx"),
        ("kernel", "stack-debug-nx"),
        ("kernel", "stack-double-fault-nx"),
        ("kernel", "stack-irq-nx"),
        ("kernel", "stack-machine-check-nx"),
        ("kernel", "stack-nmi-nx"),
        ("kernel", "stack-privilege-nx"),
    ] {
        let run_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
            .to_string();
        let status = Command::new("python3")
            .args([
                "tools/test_exception_entry.py",
                "--mode",
                mode,
                "--fault",
                fault,
                "--run-id",
                &run_id,
                "--feature-profile",
                "all",
            ])
            .status()
            .map_err(|e| format!("failed to run protection probe: {e}"))?;
        let evidence = PathBuf::from(format!("build/exception-evidence/{mode}-{fault}/{run_id}"));
        // Use the exact invocation's evidence, never a previous successful
        // run's files if this invocation failed before creating its directory.
        for profile in ["base", "smep", "smap", "both"] {
            if (fault == "smep" && !["smep", "both"].contains(&profile))
                || (fault == "smap" && !["smap", "both"].contains(&profile))
            {
                continue;
            }
            let copied = fs::copy(
                evidence.join(profile).join("serial.log"),
                format!("build/serial-protection-{profile}-{mode}-{fault}.log"),
            );
            if status.success() {
                copied.map_err(|e| format!("missing protection serial evidence: {e}"))?;
            }
            if let Ok(manifest) = fs::read_to_string(evidence.join(profile).join("manifest.json")) {
                manifests.push_str(&manifest);
                manifests.push('\n');
            } else if status.success() {
                return Err("missing protection manifest".to_string());
            }
            probes += 1;
        }
        fs::write("build/serial-protection-manifests.log", &manifests)
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("protection probe failed: {mode}/{fault}"));
        }
    }
    println!("all {probes} CPU mapping-access cases passed across four feature profiles");
    Ok(())
}

// Deliberately separate from the passing TCG payload lane: this qualification
// never converts absent metadata preservation into a skipped or passing proof.
fn test_xstate_metadata() -> Result<(), String> {
    let result = (|| {
        build_mode(BuildMode::Validation, Some("xstate-metadata-test"))?;
        ensure_test_data_image(false)?;
        smoke_qemu_phase(
            Path::new("build/serial-xstate-metadata.log"),
            Path::new(TEST_DATA_IMAGE),
            false,
            &["USER_XSTATE_METADATA_OK fields=fop,fip,fdp phases=x87,mmx fault=x87-ud reused=true reclaimed=true"],
            false,
        )
    })();
    restore_production_after(result)
}

fn test_memory() -> Result<(), String> {
    build_validation()?;
    ensure_test_data_image(false)?;
    let result = (|| {
        cargo([
            "build",
            "-p",
            "kernel",
            "--features",
            "validation-boot,memory-test-faults",
            "--target",
            "x86_64-unknown-none",
        ])?;
        write_initrd(Path::new(INITRD))?;
        create_image()?;
        smoke_qemu_phase(
            Path::new("build/serial-memory.log"),
            Path::new(TEST_DATA_IMAGE),
            false,
            &[
                "FRAME_ALLOCATOR_BITMAP_READY",
                "PERMISSION_ROLLBACK_READY root=unchanged reclaimed=true",
                "MEMORY_HYGIENE_READY bytes=4096 invalid_free=denied reused=zero",
                "FRAME_OWNERSHIP_READY stale=denied foreign=denied alias=denied pinned=denied reclaimed=true",
                "FRAME_BUFFER_USE_READY shared=denied pinned=denied stale=denied exhausted=denied reclaimed=true",
            "FRAME_USER_SHARING_READY readonly=true authority=denied exhausted=denied quota=denied allocation_points=3 revoked=true cpu=remapped reclaimed=true",
                "MEMORY_PRESSURE_READY owner_limit=64 isolated=true reclaimed=true",
                "USER_COPY_READY bounded=true permissions=true atomic=true stale=denied",
                "TLB_RETIREMENT_READY switched=true reused=true reclaimed=true",
                "IRQ_CRITICAL_SECTION_READY nested=preserved outer=restored",
            "USER_HEAP_ROLLBACK_READY allocation_points=32 foreign=denied double=denied reused=zero reclaimed=true cpu=remapped roots=isolated denied=intact",
                "NATIVE_IMAGE_PREFLIGHT_OK malformed=1 allocation_budget=0 invalid_layout=true valid_oom=true frames_unchanged=true",
                "MEMORY_ROLLBACK_READY allocation_points=10 leaked_frames=0",
                "USER_XSTATE_ROLLBACK_OK partial=0,1,2,3 reclaimed=true",
                "PIPELINE_SPAWN_ROLLBACK allocation_cutoffs=true reclaimed=true",
                "PIPELINE_SPAWN_READY atomic=true denied=true startup=true reclaimed=true",
                "CONSOLE_INTERRUPT_READY authenticated=true coalesced=true lifecycle=true reclaimed=true",
                "CONSOLE_MODE_READY authenticated=true exclusive=true lifecycle=true reclaimed=true",
                "STORED_PROGRAM_FAILURES name=head startup=denied slots=denied incarnation=denied frames_unchanged=true",
                "STORED_PROGRAM_FAILURES name=wc startup=denied slots=denied incarnation=denied frames_unchanged=true",
                "STORED_PROGRAM_FAILURES name=hex startup=denied slots=denied incarnation=denied frames_unchanged=true",
                "STORED_PROGRAM_ROLLBACK name=head allocation_points=10 frames_unchanged=true",
                "STORED_PROGRAM_ROLLBACK name=wc allocation_points=10 frames_unchanged=true",
                "STORED_PROGRAM_ROLLBACK name=hex allocation_points=10 frames_unchanged=true",
                "STORED_PROGRAM_CLEANUP_READY images=3 invalid=denied stale=denied rights=denied full=denied canceled=denied frames_unchanged=true",
                "NATIVE_SPAWN_PHYSICAL_ROLLBACK allocation_points=10 frames_unchanged=true",
                "NATIVE_SPAWN_PHYSICAL_READY cycles=32 rejected=4 restored=true frames_unchanged=true",
            "NATIVE_SPAWN_RUNTIME_READY ring3=true startup=owned stdio=exclusive terminal=exit,fault,kill,parent reclaimed=true",
            "NATIVE_SPAWN_RUNTIME_ROLLBACK allocation_points=10 startup=denied slots=denied handles=denied canceled=denied frames_unchanged=true",
            "SECURITY_GRANTED_SPAWN_READY call=71 ring3=true file=read writer=scoped replay=denied exhausted=denied reclaimed=true",
            "SECURITY_SANDBOX_READY readonly=true handles=bounded heap=bounded reuse=true reclaimed=true",
            "SECURITY_VFS_REVALIDATION_READY operations=6 revoked=denied reused=denied wake=true replay=denied reclaimed=true",
            "NATIVE_SPAWN_UTILITIES_READY images=3 stdin=true paths=scoped stdout=partial waits=true reclaimed=true",
                "SECURITY_SERVICE_AUTHORITY_READY ring3=true denied=1960 endpoint=explicit forgery=denied replay=denied queue=exhausted vfs=revoked reclaimed=true",
                "USER_SERVICE_GROUPS_READY ring3=true storm=bounded discovery=revoked peers=preserved authority=isolated reclaimed=true",
                "USER_POWER_AUTHORITY_OK",
                "USER_POWER_SERVICES_OK groups=3 members=3 capacity=exhausted discovery=revoked pending=cancelled frames=baseline",
                "USER_SERVICE_ROLLBACK_READY members=2 allocation_points=20 reclaimed=true",
                "USER_SERVICE_CONSOLE_READY storms=1 restarts=3 commands=live peer=preserved reclaimed=true",
                "USER_SERVICE_CONSOLE_PRESSURE_READY allocation=denied console=live peer=preserved reclaimed=true",
                "PROCESS_OWNER_READY full=denied rights=denied stale=denied pending=revoked generations=preserved reclaimed=true",
                "USER_FILE_EMPTY_IO_OK authority=true requests=0 reclaimed=true",
                "USER_STREAMS_READY partial=true copy_atomic=true waits=true canceled=true peers=true exhausted=true reclaimed=true",
                "USER_SHELL_READY",
                "GENOS_READY",
            ],
            false,
        )
    })();
    restore_production_after(result)?;
    println!("physical allocation rollback passed at every process construction allocation");
    Ok(())
}

fn test_sdk() -> Result<(), String> {
    let (workspace, elf) = sdk::build_external_example()?;
    build_validation()?;
    ensure_test_data_image(false)?;
    let result = (|| {
        write_initrd_with_sdk(Path::new(INITRD), Some(elf))?;
        create_image()?;
        // This explicitly packaged test application runs only when SDK.ELF is
        // present. Keep a normal production artifact even when the gate fails.
        smoke_qemu_phase(
            Path::new("build/serial-sdk.log"),
            Path::new(TEST_DATA_IMAGE),
            false,
            &[
                "SDK_HEAP_READY pages=32 exhaustion=denied unowned=denied double=denied reclaimed=true",
                "SDK_APPLICATION_READY abi=18 exit=0 reclaimed=true",
                "USER_SHELL_READY",
                "GENOS_READY",
            ],
            false,
        )
    })();
    restore_production_after(result)?;
    println!(
        "standalone SDK build and Ring 3 boot passed; source: {}",
        workspace.display()
    );
    Ok(())
}

fn benchmark() -> Result<(), String> {
    let result = benchmark_validation();
    restore_production_after(result)
}

fn benchmark_validation() -> Result<(), String> {
    build_validation()?;
    let mut samples = Vec::new();
    let data_image = Path::new("build/genos-data-benchmark.img");
    let mut evidence = String::new();
    for sample in 0..3 {
        write_partitioned_image(data_image, false)?;
        let log = PathBuf::from(format!("build/serial-benchmark-{sample}.log"));
        let started = Instant::now();
        smoke_qemu_phase(
            &log,
            data_image,
            false,
            &[
                "SERVER_TERMINAL_READY",
                "GENOS_READY",
                "SCHED_DISPATCH_BENCH_OK",
                "SCHED_CONTEXT_BENCH_OK",
            ],
            false,
        )?;
        samples.push(started.elapsed().as_millis());
        let serial = fs::read_to_string(log).map_err(|e| e.to_string())?;
        for line in serial.lines().filter(|line| {
            line.starts_with("SCHED_DISPATCH_BENCH ") || line.starts_with("SCHED_CONTEXT_BENCH ")
        }) {
            evidence.push_str(&format!("sample {sample}: {line}\n"));
        }
    }
    samples.sort_unstable();
    let version = |program: &str| -> String {
        Command::new(program)
            .arg("--version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .unwrap_or("unknown")
                    .to_string()
            })
            .unwrap_or_else(|| "unknown".to_string())
    };
    let mut sizes = String::new();
    for path in [
        "target/x86_64-unknown-none/debug/kernel",
        "target/x86_64-unknown-uefi/debug/bootloader.efi",
        USER_INIT,
        USER_SHELL,
        IMAGE,
    ] {
        let bytes = fs::metadata(path).map_err(|e| e.to_string())?.len();
        sizes.push_str(&format!("| `{path}` | {bytes} |\n"));
    }
    let report = format!("# GenOS development benchmark\n\nHost: {} / {}. {}. {}.\n\nThree separate QEMU q35 boots, 512 MiB RAM, no NIC, fresh disposable data disk each run, headless serial terminal. The normal user disk is not used. Validation boot policy; development kernel; optimized userspace.\n\n| Metric | Milliseconds |\n|---|---:|\n| Fastest boot | {} |\n| Median boot | {} |\n| Slowest boot | {} |\n\nTiming starts before QEMU launch and ends after its serial readiness markers and process teardown. It includes firmware, kernel acceptance probes, fresh-volume initialization, and up to 100 ms harness polling. These are end-to-end development-boot observations, not kernel-only latency or comparative speed claims.\n\n| Artifact | Bytes on disk |\n|---|---:|\n{}\nThe disk image is sparse; apparent size is shown, not resident memory or allocated disk blocks.\n\n```text\n{}```\n\nReproduce with `cargo xtask bench`. Raw logs: `build/serial-benchmark-0.log` through `build/serial-benchmark-2.log`.\n",
        std::env::consts::OS, std::env::consts::ARCH, version("qemu-system-x86_64"), version("rustc"),
        samples[0], samples[1], samples[2], sizes, evidence);
    fs::write("build/benchmarks.md", report).map_err(|e| e.to_string())?;
    println!(
        "benchmark report: build/benchmarks.md (median {} ms)",
        samples[1]
    );
    Ok(())
}

fn restore_production_after(result: Result<(), String>) -> Result<(), String> {
    let restored = build().and_then(|()| verify_production_fault_hooks_absent());
    match (result, restored) {
        (Err(test), Err(restore)) => Err(format!(
            "{test}\nRestoring the production image also failed: {restore}"
        )),
        (Err(error), _) | (_, Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn test_network() -> Result<(), String> {
    test_network_samples(1, false)
}

fn test_network_samples(count: usize, measurement: bool) -> Result<(), String> {
    let result = (|| {
        build_network_test_image()?;
        for sample in 0..count {
            if measurement {
                // No guest is running: this is a host fixture dependency, not
                // an extension of any existing guest deadline. Never evict an
                // unrelated listener; time out if its port stays unavailable.
                let started = Instant::now();
                loop {
                    match TcpListener::bind((Ipv4Addr::LOCALHOST, 18080)) {
                        Ok(probe) => {
                            drop(probe);
                            break;
                        }
                        Err(error)
                            if error.kind() == std::io::ErrorKind::AddrInUse
                                && started.elapsed() < Duration::from_secs(90) =>
                        {
                            thread::sleep(Duration::from_millis(100))
                        }
                        Err(error) => return Err(format!("network fixture unavailable: {error}")),
                    }
                }
                println!(
                    "NETWORK_SAMPLE index={} host_fixture_wait_ms={}",
                    sample + 1,
                    started.elapsed().as_millis()
                );
            }
            ensure_test_data_image(measurement)?;
            smoke_network_qemu()?;
        }
        Ok(())
    })();
    restore_production_after(result)?;
    let normal_server_result = (|| {
        build_validation()?;
        smoke_network_without_http_server()
    })();
    restore_production_after(normal_server_result)
}

fn build_network_test_image() -> Result<(), String> {
    build_mode(BuildMode::Validation, Some("network-test-faults"))
}

fn verify_production_fault_hooks_absent() -> Result<(), String> {
    let kernel = fs::read("target/x86_64-unknown-none/debug/kernel")
        .map_err(|error| format!("failed to inspect production kernel: {error}"))?;
    for forbidden in [
        b"TCP_FAULT_DATA_DROP_INJECTED".as_slice(),
        b"MEMORY_ROLLBACK_READY".as_slice(),
        b"NATIVE_IMAGE_PREFLIGHT_OK".as_slice(),
        b"PIPELINE_SPAWN_READY".as_slice(),
        b"CONSOLE_INTERRUPT_READY".as_slice(),
        b"CONSOLE_MODE_READY".as_slice(),
        b"PIPELINE_SPAWN_ROLLBACK".as_slice(),
        b"NATIVE_SPAWN_PHYSICAL_READY".as_slice(),
        b"NATIVE_SPAWN_PHYSICAL_ROLLBACK".as_slice(),
        b"TCP_FAULT_REORDER_HELD".as_slice(),
        b"TCP_FAULT_REORDER_RELEASED".as_slice(),
    ] {
        if kernel
            .windows(forbidden.len())
            .any(|window| window == forbidden)
        {
            return Err("production kernel contains a network fault-injection hook".to_string());
        }
    }
    println!("production kernel excludes network fault-injection hooks");
    Ok(())
}

fn inspect_data_command() -> Result<(), String> {
    let report = inspect_filesystem_image(Path::new(DATA_IMAGE))?;
    println!(
        "GenOS data image: {} valid slot(s), {} invalid slot(s)",
        report.valid_slots.len(),
        report.invalid_slots.len()
    );
    for slot in report.valid_slots {
        println!(
            "slot={} generation={} files={}",
            slot.slot,
            slot.generation,
            slot.entries.len()
        );
        for entry in slot.entries {
            println!(
                "  {} kind={} bytes={}",
                entry.path,
                if entry.directory { "dir" } else { "file" },
                entry.data.len()
            );
        }
    }
    Ok(())
}

fn repair_data_command() -> Result<(), String> {
    match repair_filesystem_image(Path::new(DATA_IMAGE))? {
        RepairOutcome::Repaired {
            source_slot,
            target_slot,
            generation,
        } => println!(
            "GenOS data image repaired: source_slot={source_slot} target_slot={target_slot} generation={generation}"
        ),
        RepairOutcome::Healthy => {
            println!("GenOS data image is healthy: both snapshots are valid")
        }
    }
    Ok(())
}

fn clean() -> Result<(), String> {
    clean_generated_files(Path::new(BUILD_DIR))
}

fn clean_generated_files(directory: &Path) -> Result<(), String> {
    if !directory.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(directory).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_name() == "genos-data.img" {
            continue;
        }
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if file_type.is_dir() {
            fs::remove_dir_all(entry.path()).map_err(|e| e.to_string())?;
        } else {
            fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn cargo<I, S>(args: I) -> Result<(), String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let status = Command::new("cargo")
        .args(args)
        .status()
        .map_err(|e| format!("failed to run cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cargo exited with {status}"))
    }
}

fn write_initrd(path: &Path) -> Result<(), String> {
    write_initrd_with_sdk(path, None)
}

fn write_initrd_with_sdk(path: &Path, sdk_elf: Option<Vec<u8>>) -> Result<(), String> {
    let user_init =
        fs::read(USER_INIT).map_err(|error| format!("failed to read {USER_INIT}: {error}"))?;
    let user_shell =
        fs::read(USER_SHELL).map_err(|error| format!("failed to read {USER_SHELL}: {error}"))?;
    let mut files = vec![
        (
            "README.TXT",
            b"Welcome to GenOS.\nThis file lives in the V1 RAM disk.\n".to_vec(),
        ),
        ("USER.TXT", b"user.name=genos\nhome=/users/genos\n".to_vec()),
        (
            "NOTES.TXT",
            b"INIT.ELF is a separately built GenOS userspace executable.\n".to_vec(),
        ),
        ("INIT.ELF", user_init),
        ("SHELL.ELF", user_shell),
    ];
    files.extend(programs::build()?);
    if let Some(elf) = sdk_elf {
        files.push(("SDK.ELF", elf));
    }

    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"GRD1");
    bytes.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for (name, data) in files {
        bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&data);
    }
    fs::write(path, bytes).map_err(|e| e.to_string())
}

fn create_image() -> Result<(), String> {
    create_image_for(BuildMode::Normal)
}

fn create_image_for(mode: BuildMode) -> Result<(), String> {
    let bootloader = Path::new(mode.bootloader_path());
    let kernel = Path::new(mode.kernel_path());
    if !bootloader.exists() {
        return Err(format!("missing {}", bootloader.display()));
    }
    if !kernel.exists() {
        return Err(format!("missing {}", kernel.display()));
    }

    let image = Path::new(IMAGE);
    let file = File::create(image).map_err(|e| e.to_string())?;
    file.set_len(64 * 1024 * 1024).map_err(|e| e.to_string())?;

    run_tool("mformat", ["-i", IMAGE, "-F", "::"])?;
    run_tool("mmd", ["-i", IMAGE, "::/EFI"])?;
    run_tool("mmd", ["-i", IMAGE, "::/EFI/BOOT"])?;
    run_tool("mmd", ["-i", IMAGE, "::/EFI/GENOS"])?;
    run_tool(
        "mcopy",
        [
            "-i",
            IMAGE,
            bootloader.to_str().ok_or("invalid bootloader path")?,
            "::/EFI/BOOT/BOOTX64.EFI",
        ],
    )?;
    run_tool(
        "mcopy",
        [
            "-i",
            IMAGE,
            kernel.to_str().ok_or("invalid kernel path")?,
            "::/EFI/GENOS/KERNEL.ELF",
        ],
    )?;
    run_tool("mcopy", ["-i", IMAGE, INITRD, "::/EFI/GENOS/INITRD.GRD"])?;
    Ok(())
}

fn ensure_data_image() -> Result<(), String> {
    ensure_partitioned_image(Path::new(DATA_IMAGE))
}

fn ensure_test_data_image(reset: bool) -> Result<(), String> {
    let path = Path::new(TEST_DATA_IMAGE);
    if reset {
        write_partitioned_image(path, false)?;
    }
    ensure_partitioned_image(path)
}

fn ensure_partitioned_image(path: &Path) -> Result<(), String> {
    match fs::read(path) {
        Ok(bytes) => valid_genos_partition(&bytes).map(|_| ()).map_err(|error| {
            format!(
                "{}: {error}; preserving existing data image for explicit recovery",
                path.display()
            )
        }),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && fs::symlink_metadata(path).is_err() =>
        {
            write_partitioned_image(path, false)
        }
        Err(error) => Err(format!(
            "cannot read {}: {error}; existing image was not replaced",
            path.display()
        )),
    }
}

fn write_partitioned_image(path: &Path, corrupt_slots: bool) -> Result<(), String> {
    let mut bytes = vec![0u8; DATA_IMAGE_BYTES];
    let sectors = DATA_IMAGE_BYTES / 512 - PARTITION_START_LBA;
    let entry = 446;
    bytes[entry + 4] = PARTITION_TYPE_GENOS;
    bytes[entry + 8..entry + 12].copy_from_slice(&(PARTITION_START_LBA as u32).to_le_bytes());
    bytes[entry + 12..entry + 16].copy_from_slice(&(sectors as u32).to_le_bytes());
    bytes[510] = 0x55;
    bytes[511] = 0xaa;
    if corrupt_slots {
        let partition = PARTITION_START_LBA * 512;
        for offset in SLOT_OFFSETS {
            bytes[partition + offset * 512..partition + offset * 512 + SLOT_BYTES].fill(0x5a);
        }
    }
    fs::write(path, bytes).map_err(|error| error.to_string())
}

fn valid_genos_partition(bytes: &[u8]) -> Result<(usize, usize), String> {
    if bytes.len() < 512 || bytes[510..512] != [0x55, 0xaa] {
        return Err("missing MBR signature".to_string());
    }
    for index in 0..4 {
        let offset = 446 + index * 16;
        if !matches!(
            bytes[offset + 4],
            PARTITION_TYPE_GENOS | PARTITION_TYPE_GENOS_READ_ONLY
        ) {
            continue;
        }
        let start = u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().unwrap()) as usize;
        let sectors =
            u32::from_le_bytes(bytes[offset + 12..offset + 16].try_into().unwrap()) as usize;
        if start > 0
            && sectors > SLOT_SECTORS * 2
            && start
                .checked_add(sectors)
                .is_some_and(|end| end <= bytes.len() / 512)
        {
            return Ok((start, sectors));
        }
    }
    Err("GenOS MBR partition not found or out of bounds".to_string())
}

fn run_tool<I, S>(program: &str, args: I) -> Result<(), String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("failed to run {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}

fn smoke_qemu() -> Result<(), String> {
    smoke_qemu_phase(
        Path::new("build/serial-persistence-create.log"),
        Path::new(TEST_DATA_IMAGE),
        false,
        &[
            "PARTITION_DISCOVERED",
            "BLOCK_CACHE_READY",
            "BLOCK_CACHE_HIT_OK",
            "PERSISTENT_STORAGE_CREATED",
            "USER_DURABLE_WRITE_OK",
            "USER_FILE_QUOTA_STREAM_OK bytes=8193 large=1 handles=4 cleanup=complete",
            "USER_SHELL_READY",
        ],
        false,
    )?;
    inspect_persistent_image(false)?;
    smoke_qemu_phase(
        Path::new("build/serial.log"),
        Path::new(TEST_DATA_IMAGE),
        false,
        &["PERSISTENT_STORAGE_RESTORED", "USER_DURABLE_RESTORE_OK"],
        true,
    )?;
    smoke_serial_terminal_input()?;

    create_read_only_recovery_image()?;
    smoke_qemu_phase(
        Path::new("build/serial-storage-read-only.log"),
        Path::new(READ_ONLY_DATA_IMAGE),
        false,
        &[
            "PARTITION_DISCOVERED scheme=mbr type=0x7e",
            "PERSISTENT_STORAGE_READ_ONLY",
            "USER_STORAGE_READ_ONLY_OK",
            "USER_READ_ONLY_MUTATION_DENIED_OK",
            "USER_DURABLE_RESTORE_OK",
            "USER_RAMFS_TEMP_APP_OK",
            "USER_SHELL_READY",
        ],
        false,
    )?;

    simulate_torn_write(Path::new(TEST_DATA_IMAGE))?;
    inspect_persistent_image(true)?;
    fs::copy(TEST_DATA_IMAGE, REPAIR_DATA_IMAGE)
        .map_err(|error| format!("failed to create repair test image: {error}"))?;
    match repair_filesystem_image(Path::new(REPAIR_DATA_IMAGE))? {
        RepairOutcome::Repaired { .. } => {}
        RepairOutcome::Healthy => {
            return Err("torn repair test unexpectedly found a healthy image".to_string());
        }
    }
    inspect_persistent_image_at(Path::new(REPAIR_DATA_IMAGE), false)?;
    smoke_qemu_phase(
        Path::new("build/serial-storage-recovery.log"),
        Path::new(TEST_DATA_IMAGE),
        false,
        &[
            "PERSISTENT_STORAGE_RECOVERED_TORN_WRITE",
            "CRASH_SAFE_STORAGE_READY",
            "USER_STORAGE_STATUS_VISIBLE_OK",
            "USER_RAMFS_TEMP_APP_OK",
            "USER_DURABLE_RESTORE_OK",
            "USER_FILE_QUOTA_STREAM_OK bytes=8193 large=1 handles=4 cleanup=complete",
            "USER_SHELL_READY",
        ],
        false,
    )?;
    inspect_persistent_image(false)?;

    ensure_failure_image()?;
    smoke_qemu_phase(
        Path::new("build/serial-storage-failure.log"),
        Path::new(FAILURE_DATA_IMAGE),
        false,
        &[
            "PERSISTENT_STORAGE_UNAVAILABLE",
            "USER_STORAGE_FAILURE_VISIBLE_OK",
            "STORAGE_FAILURE_SURFACE_READY",
            "USER_RAMFS_TEMP_APP_OK",
            "USER_STORAGE_UNAVAILABLE_MUTATION_DENIED_OK",
            "USER_SHELL_READY",
        ],
        false,
    )?;
    test_network()
}

fn validation_command(
    firmware: &Path,
    data_image: &Path,
    read_only: bool,
) -> Result<Command, String> {
    let mut command = reference_vm::command()?;
    command
        .arg("-drive")
        .arg(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            firmware.display()
        ))
        .arg("-drive")
        .arg(format!(
            "{},file={IMAGE}",
            reference_vm::profile()?.get("boot_drive")
        ))
        .arg("-device")
        .arg(reference_vm::profile()?.get("storage_controller"))
        .arg("-drive")
        .arg(format!(
            "if=none,id=genos-data,format=raw,cache=writeback,file={}{}",
            data_image.display(),
            if read_only { ",readonly=on" } else { "" }
        ))
        .arg("-device")
        .arg(reference_vm::profile()?.get("storage_device"));
    Ok(command)
}

fn smoke_qemu_phase(
    serial_log: &Path,
    data_image: &Path,
    read_only: bool,
    required_markers: &[&str],
    require_full_smoke: bool,
) -> Result<(), String> {
    let label = serial_log
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("invalid serial log label")?;
    let mut evidence = validation_run::Evidence::new(label, Some(serial_log))?;
    let result = (|| {
        let firmware = find_ovmf_code()?;
        let mut command = validation_command(&firmware, data_image, read_only)?;
        command.args(["-net", "none"]);
        evidence.run(
            &mut command,
            &firmware,
            data_image,
            evidence_contract::Contract::phase(required_markers, require_full_smoke),
            validation_run::RunPolicy::boot(60, if require_full_smoke { 12 } else { 0 }),
            |_| Ok(()),
        )
    })();
    evidence.finish(result)
}

fn smoke_serial_terminal_input() -> Result<(), String> {
    let mut evidence =
        validation_run::Evidence::new("serial-input", Some(Path::new("build/serial-input.log")))?;
    let result = (|| {
        let firmware = find_ovmf_code()?;
        let mut command = validation_command(&firmware, Path::new(TEST_DATA_IMAGE), false)?;
        command.args(["-net", "none"]);
        evidence.run(
            &mut command,
            &firmware,
            Path::new(TEST_DATA_IMAGE),
            evidence_contract::Contract::phase(&[], false),
            validation_run::RunPolicy::serial(),
            |_| Ok(()),
        )
    })();
    evidence.finish(result)
}

const NETWORK_SMOKE_HTTP_REQUEST: &[u8] =
    b"GET / HTTP/1.1\r\nHost: genos.test\r\nConnection: close\r\n\r\n";

fn read_network_smoke_http_request(stream: &mut TcpStream) -> Result<bool, String> {
    // A nonblocking listener's accepted sockets can inherit O_NONBLOCK. An
    // immediate WouldBlock is not an empty guest request, even when a later
    // read timeout is configured on that socket.
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let mut request = [0u8; 512];
    let mut read = 0usize;
    while read < request.len() {
        match stream.read(&mut request[read..]) {
            Ok(0) => break,
            Ok(bytes) => {
                read += bytes;
                if request[..read].windows(4).any(|end| end == b"\r\n\r\n") {
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("HTTP request read failed: {error}")),
        }
    }
    Ok(&request[..read] == NETWORK_SMOKE_HTTP_REQUEST)
}

fn smoke_network_qemu() -> Result<(), String> {
    let mut evidence =
        validation_run::Evidence::new("network", Some(Path::new("build/serial-network.log")))?;
    let result = (|| {
        let inbound_reservation = TcpListener::bind("127.0.0.1:0")
            .map_err(|error| format!("failed to reserve inbound TCP probe port: {error}"))?;
        let inbound_host_port = inbound_reservation
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        drop(inbound_reservation);
        let owner_reservation = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let owner_host_port = owner_reservation
            .local_addr()
            .map_err(|e| e.to_string())?
            .port();
        drop(owner_reservation);
        let listener = TcpListener::bind("0.0.0.0:18080")
            .map_err(|error| format!("failed to bind network smoke server: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let (server_sender, server_receiver) = mpsc::channel();
        let (server_stop_sender, server_stop_receiver) = mpsc::channel();
        let server = thread::spawn(move || {
            // Cross-architecture TCG and loaded CI hosts need the same 120-second
            // wall-clock budget as the other boot gates; evidence requirements are unchanged.
            let deadline = Instant::now() + Duration::from_secs(120);
            let mut accepted = 0usize;
            while Instant::now() < deadline {
                match server_stop_receiver.try_recv() {
                    Ok(()) | Err(mpsc::TryRecvError::Disconnected) => break,
                    Err(mpsc::TryRecvError::Empty) => {}
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let request_valid = match read_network_smoke_http_request(&mut stream) {
                            Ok(valid) => valid,
                            Err(error) => {
                                eprintln!("network smoke HTTP host request failed: {error}");
                                false
                            }
                        };
                        if !request_valid {
                            let _ = server_sender.send(false);
                            return;
                        }
                        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nGENOS_OK";
                        let _ = stream.write_all(response);
                        let _ = stream.flush();
                        accepted += 1;
                        if accepted == 2 {
                            // The guest's independent HTTP markers prove that both
                            // responses arrived. Do not fail this host helper when
                            // the bounded guest closes immediately after reading
                            // and the host observes that close during flush.
                            let _ = server_sender.send(true);
                            return;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
            let _ = server_sender.send(false);
        });

        let firmware = find_ovmf_code()?;
        let mut command = validation_command(&firmware, Path::new(TEST_DATA_IMAGE), false)?;
        command
            .arg("-netdev")
            .arg(format!(
                "{},hostfwd=tcp:127.0.0.1:{inbound_host_port}-:18081,hostfwd=tcp:127.0.0.1:{owner_host_port}-:18082",
                reference_vm::profile()?.get("network_backend")
            ))
            .arg("-device")
            .arg(reference_vm::profile()?.get("network_device"));
        command.arg("-object").arg(format!(
            "filter-dump,id=n13capture,netdev=net0,file={}",
            evidence.directory.join("cross-owner.pcap").display()
        ));
        let (inbound_trigger_sender, inbound_trigger_receiver) = mpsc::channel();
        let (inbound_sender, inbound_receiver) = mpsc::channel();
        let inbound_client = thread::spawn(move || {
            if inbound_trigger_receiver
                .recv_timeout(Duration::from_secs(45))
                .is_err()
            {
                let _ = inbound_sender.send(false);
                return;
            }
            let address = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, inbound_host_port));
            // Two concurrent clients: both must be connected before either sends,
            // so the guest serves two established passive streams at once.
            let connect_barrier = Arc::new(Barrier::new(2));
            let send_barrier = Arc::new(Barrier::new(2));
            let mut workers = Vec::new();
            let (owner_done_a, owner_wait_a) = mpsc::channel();
            let (owner_done_b, owner_wait_b) = mpsc::channel();
            let mut owner_waits = [owner_wait_a, owner_wait_b].into_iter();
            // The third connection belongs to a separately spawned Ring 3
            // process, whose listener is published after the shell accepts.
            workers.push(thread::spawn(move || -> bool {
                let address =
                    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, owner_host_port));
                let deadline = Instant::now() + Duration::from_secs(20);
                while Instant::now() < deadline {
                    if let Ok(mut stream) =
                        TcpStream::connect_timeout(&address, Duration::from_millis(200))
                    {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_nodelay(true);
                        thread::sleep(Duration::from_millis(250));
                        let mut response = [0u8; 17];
                        // Exercise real byte-stream receives across scheduler
                        // advances; the capture gate requires both fragments.
                        if stream.write_all(b"GENOS_OW").is_ok()
                            && {
                                thread::sleep(Duration::from_millis(250));
                                stream.write_all(b"NER_CHILD").is_ok()
                            }
                            && stream.read_exact(&mut response).is_ok()
                            && &response == b"GENOS_OWNER_CHILD"
                        {
                            let _ = owner_done_a.send(());
                            let _ = owner_done_b.send(());
                            return true;
                        }
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                false
            }));
            for scenario in 0..2 {
                let owner_wait = owner_waits.next().expect("two owner barriers");
                let connect_barrier = Arc::clone(&connect_barrier);
                let send_barrier = Arc::clone(&send_barrier);
                workers.push(thread::spawn(move || -> bool {
                    let exchanges = if scenario == 0 {
                        (0..3)
                            .map(|index| {
                                (
                                    format!("GENOS_PING_LOSS_{index}").into_bytes(),
                                    format!("GENOS_PONG_LOSS_{index}").into_bytes(),
                                )
                            })
                            .collect::<Vec<_>>()
                    } else {
                        let mut first = vec![b'a'; 128];
                        let mut second = vec![b'b'; 128];
                        first[..b"GENOS_PING_REORDER_A".len()]
                            .copy_from_slice(b"GENOS_PING_REORDER_A");
                        second[..b"GENOS_PING_REORDER_B".len()]
                            .copy_from_slice(b"GENOS_PING_REORDER_B");
                        let mut expected_first = first.clone();
                        let mut expected_second = second.clone();
                        expected_first[..b"GENOS_PONG_REORDER_A".len()]
                            .copy_from_slice(b"GENOS_PONG_REORDER_A");
                        expected_second[..b"GENOS_PONG_REORDER_B".len()]
                            .copy_from_slice(b"GENOS_PONG_REORDER_B");
                        first.extend_from_slice(&second);
                        expected_first.extend_from_slice(&expected_second);
                        let mut exchanges = vec![(first, expected_first)];
                        for index in 2..8 {
                            let mut request = vec![b'a' + index as u8; 128];
                            let prefix = format!("GENOS_PING_STREAM_{index}");
                            request[..prefix.len()].copy_from_slice(prefix.as_bytes());
                            let mut response = request.clone();
                            let prefix = format!("GENOS_PONG_STREAM_{index}");
                            response[..prefix.len()].copy_from_slice(prefix.as_bytes());
                            exchanges.push((request, response));
                        }
                        exchanges
                    };
                    connect_barrier.wait();
                    let deadline = Instant::now() + Duration::from_secs(20);
                    let mut first_attempt = true;
                    while Instant::now() < deadline {
                        let connection =
                            TcpStream::connect_timeout(&address, Duration::from_millis(200));
                        let Ok(mut stream) = connection else {
                            if first_attempt {
                                send_barrier.wait();
                                first_attempt = false;
                            }
                            thread::sleep(Duration::from_millis(100));
                            continue;
                        };
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_nodelay(true);
                        if first_attempt {
                            send_barrier.wait();
                            first_attempt = false;
                        }
                        // Give Ring 3 time to claim both completed handshakes. This
                        // keeps the fault proof on accepted streams rather than the
                        // separate one-segment early-handshake buffer.
                        thread::sleep(Duration::from_millis(250));
                        // Half-close only after the response arrives: slirp aborts
                        // a forwarded connection whose host side reaches EOF while
                        // the guest-side connection is still being established.
                        let mut exchanged = true;
                        for (request, expected) in &exchanges {
                            if stream.write_all(request).is_err() || stream.flush().is_err() {
                                exchanged = false;
                                break;
                            }
                            let mut response = vec![0u8; expected.len()];
                            if stream.read_exact(&mut response).is_err() || response != *expected {
                                exchanged = false;
                                break;
                            }
                        }
                        if !exchanged {
                            thread::sleep(Duration::from_millis(250));
                            continue;
                        }
                        // Keep the shell-owned streams open until the independent
                        // owner has echoed its bytes. Failure remains bounded even
                        // if that owner never accepts or responds.
                        if owner_wait.recv_timeout(Duration::from_secs(20)).is_err() {
                            return false;
                        }
                        let half_closed = stream.shutdown(Shutdown::Write).is_ok();
                        let mut trailing = [0u8; 1];
                        let closed = matches!(stream.read(&mut trailing), Ok(0));
                        if half_closed && closed {
                            return true;
                        }
                        thread::sleep(Duration::from_millis(250));
                    }
                    false
                }));
            }
            let mut all_ok = true;
            for worker in workers {
                all_ok &= worker.join().unwrap_or(false);
            }
            let _ = inbound_sender.send(all_ok);
        });
        let mut inbound_triggered = false;
        let mut owner_reaped = false;
        let guest_result = evidence.run(
            &mut command,
            &firmware,
            Path::new(TEST_DATA_IMAGE),
            evidence_contract::Contract::network(false),
            validation_run::RunPolicy::boot(120, 0),
            |line| {
                owner_reaped |= line.ends_with(" text=reaped job 1 exited status=0");
                if !inbound_triggered && line == "USER_SOCKET_PASSIVE_LISTENER_READY" {
                    inbound_trigger_sender.send(()).map_err(|e| e.to_string())?;
                    inbound_triggered = true;
                }
                Ok(())
            },
        );
        let _ = server_stop_sender.send(());
        drop(inbound_trigger_sender);
        let server_ok = server_receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false);
        let inbound_ok = inbound_receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false);
        let _ = server.join();
        let _ = inbound_client.join();
        guest_result?;
        if !server_ok || !inbound_ok || !owner_reaped {
            return Err(format!(
                "network host protocol witnesses failed: HTTP={server_ok} inbound={inbound_ok} owner_reaped={owner_reaped}"
            ));
        }
        let capture = fs::read(evidence.directory.join("cross-owner.pcap"))
            .map_err(|e| format!("missing cross-owner NIC capture: {e}"))?;
        tcp_owner_capture::verify(&capture)?;
        fs::write(evidence.directory.join("cross-owner-host.txt"), format!(
            "independent_ring3_child=true\nchild_reaped=true\nshell_port=18081\nchild_port=18082\nhost_protocol_witnesses=true\nwire_overlap=true\npcap_bytes={}\n", capture.len()
        )).map_err(|e| e.to_string())?;
        println!("network smoke passed: DHCP, ICMP, DNS, TCP/HTTP, cross-owner Ring 3 streams and capture, and timeout policy");
        Ok(())
    })();
    evidence.finish(result)
}

fn smoke_network_without_http_server() -> Result<(), String> {
    let mut evidence = validation_run::Evidence::new(
        "network-without-http",
        Some(Path::new("build/serial-network-normal-run.log")),
    )?;
    let result = (|| {
        let firmware = find_ovmf_code()?;
        let mut command = validation_command(&firmware, Path::new(TEST_DATA_IMAGE), false)?;
        command
            .arg("-netdev")
            .arg(reference_vm::profile()?.get("network_backend"))
            .arg("-device")
            .arg(reference_vm::profile()?.get("network_device"));
        evidence.run(
            &mut command,
            &firmware,
            Path::new(TEST_DATA_IMAGE),
            evidence_contract::Contract::network(true),
            // Match the main network gate on cross-architecture TCG hosts.
            // Required protocol proofs and freshness checks remain unchanged.
            validation_run::RunPolicy::boot(120, 0),
            |_| Ok(()),
        )
    })();
    evidence.finish(result)
}

#[derive(Debug, Eq, PartialEq)]
struct InspectedEntry {
    path: String,
    directory: bool,
    data: Vec<u8>,
}

#[derive(Debug, Eq, PartialEq)]
struct InspectedSlot {
    version: u8,
    slot: usize,
    generation: u64,
    entries: Vec<InspectedEntry>,
}

#[derive(Debug, Eq, PartialEq)]
struct ImageReport {
    valid_slots: Vec<InspectedSlot>,
    invalid_slots: Vec<usize>,
}

fn inspect_persistent_image(expect_torn_slot: bool) -> Result<(), String> {
    inspect_persistent_image_at(Path::new(TEST_DATA_IMAGE), expect_torn_slot)
}

fn inspect_persistent_image_at(path: &Path, expect_torn_slot: bool) -> Result<(), String> {
    let report = inspect_filesystem_image(path)?;
    if report.valid_slots.is_empty()
        || (expect_torn_slot && report.valid_slots.len() != 1)
        || report.invalid_slots.len() != usize::from(expect_torn_slot)
    {
        return Err(format!("unexpected GenOS slot state: {report:?}"));
    }
    let slot = report
        .valid_slots
        .iter()
        .max_by_key(|slot| (slot.generation, std::cmp::Reverse(slot.slot)))
        .ok_or("GenOS image has no valid snapshot")?;
    let persistent = slot
        .entries
        .iter()
        .find(|entry| entry.path == "/USER/PERSIST.TXT")
        .map(|entry| entry.data.as_slice());
    let unrelated = slot
        .entries
        .iter()
        .find(|entry| entry.path == "/USER/KEEP.TXT")
        .map(|entry| entry.data.as_slice());
    let shell = slot
        .entries
        .iter()
        .find(|entry| entry.path == "/USER/SHELL.TXT")
        .map(|entry| entry.data.as_slice());
    if persistent != Some(b"GenOS persistent storage survived a reboot.")
        || unrelated != Some(b"unrelated file remains intact")
        || shell != Some(b"Ring 3 shell file mutation is ready.")
        || slot.entries.iter().any(|entry| {
            entry.path.starts_with("/TMP/") || matches!(entry.path.as_str(), "/USER/Q" | "/USER/QX")
        })
    {
        return Err(
            "persistent image contents or RAM-filesystem separation are invalid".to_string(),
        );
    }
    Ok(())
}

fn inspect_filesystem_image(path: &Path) -> Result<ImageReport, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    inspect_filesystem_bytes(&bytes)
}

fn inspect_filesystem_bytes(bytes: &[u8]) -> Result<ImageReport, String> {
    let (partition_start, sectors) = valid_genos_partition(bytes)?;
    let mut report = ImageReport {
        valid_slots: Vec::new(),
        invalid_slots: Vec::new(),
    };
    for (slot, slot_offset) in SLOT_OFFSETS.iter().enumerate() {
        let start = (partition_start + slot_offset) * 512;
        let snapshot = &bytes[start..start + SLOT_BYTES];
        if snapshot.iter().all(|byte| *byte == 0) {
            continue;
        }
        let external = if snapshot[4..6] == 4u16.to_le_bytes() {
            if sectors < 81 + 2 * 4096 {
                return Err("GFS2 v4 payload exceeds partition".into());
            }
            let base = (partition_start + 81 + slot * 4096) * 512;
            Some(&bytes[base..base + (2 << 20)])
        } else {
            None
        };
        match decode_filesystem_slot(slot, snapshot, external) {
            Ok(valid) => report.valid_slots.push(valid),
            Err(_) => report.invalid_slots.push(slot),
        }
    }
    Ok(report)
}

fn decode_filesystem_slot(
    slot: usize,
    snapshot: &[u8],
    external: Option<&[u8]>,
) -> Result<InspectedSlot, String> {
    if snapshot.len() != SLOT_BYTES
        || &snapshot[..4] != b"GFS2"
        || u16::from_le_bytes([snapshot[4], snapshot[5]]) != if external.is_some() { 4 } else { 3 }
        || snapshot[6] == 0
        || snapshot[6] > 30
        || snapshot[7] != 0xa5
    {
        return Err("invalid GenOS filesystem slot header".to_string());
    }
    let used = u32::from_le_bytes(snapshot[16..20].try_into().unwrap()) as usize;
    if !(SNAPSHOT_HEADER_BYTES..=SLOT_BYTES).contains(&used) || (external.is_some() && used > 3072)
    {
        return Err("invalid GenOS filesystem used length".to_string());
    }
    let expected = u32::from_le_bytes(
        snapshot[SNAPSHOT_CHECKSUM_OFFSET..SNAPSHOT_CHECKSUM_OFFSET + 4]
            .try_into()
            .unwrap(),
    );
    if snapshot_checksum(snapshot) != expected {
        return Err("invalid GenOS filesystem slot checksum".to_string());
    }
    let generation = u64::from_le_bytes(snapshot[8..16].try_into().unwrap());
    let mut cursor = SNAPSHOT_HEADER_BYTES;
    let mut payload = 0;
    let mut entries = Vec::new();
    for index in 0..snapshot[6] as usize {
        if cursor + 4 > used {
            return Err("truncated GenOS filesystem entry".to_string());
        }
        let path_len = snapshot[cursor] as usize;
        let directory = match snapshot[cursor + 1] {
            1 => false,
            2 => true,
            _ => return Err("invalid GenOS filesystem entry kind".to_string()),
        };
        let data_len = u16::from_le_bytes([snapshot[cursor + 2], snapshot[cursor + 3]]) as usize;
        let start = payload;
        let length = if external.is_some() {
            let offset = 3072 + index * 4;
            let len = u32::from_le_bytes(snapshot[offset..offset + 4].try_into().unwrap()) as usize;
            if data_len != 0 || len > 1 << 20 {
                return Err("invalid GFS2 v4 length".into());
            }
            len
        } else {
            data_len
        };
        payload += length;
        if data_len > 8192
            || payload > external.map_or(17 * 1024, <[u8]>::len)
            || path_len == 0
            || (directory && length != 0)
        {
            return Err("invalid GenOS filesystem entry header".to_string());
        }
        let path_start = cursor + 4;
        let data_start = path_start
            .checked_add(path_len)
            .ok_or("filesystem path overflow")?;
        let end = data_start
            .checked_add(data_len)
            .filter(|end| *end <= used)
            .ok_or("filesystem data overflow")?;
        let path = String::from_utf8(snapshot[path_start..data_start].to_vec())
            .map_err(|_| "filesystem path is not UTF-8")?;
        if !path.starts_with("/USER/")
            || path.len() > 64
            || path[1..].split('/').any(|component| {
                component.is_empty()
                    || matches!(component, "." | "..")
                    || !component.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
                    })
            })
            || entries
                .iter()
                .any(|entry: &InspectedEntry| entry.path.eq_ignore_ascii_case(&path))
        {
            return Err("filesystem path is invalid or duplicated".to_string());
        }
        let parent = path
            .rsplit_once('/')
            .map(|(parent, _)| parent)
            .unwrap_or("");
        if parent != "/USER"
            && !entries
                .iter()
                .any(|entry| entry.directory && entry.path.eq_ignore_ascii_case(parent))
        {
            return Err("filesystem parent directory is absent or out of order".to_string());
        }
        entries.push(InspectedEntry {
            path,
            directory,
            data: external
                .map_or(&snapshot[data_start..end], |data| &data[start..payload])
                .to_vec(),
        });
        cursor = end;
    }
    if cursor != used {
        return Err("filesystem entry table does not match used length".to_string());
    }
    if let Some(data) = external {
        for (page, bytes) in data[..payload].chunks(4096).enumerate() {
            let offset = 4096 + page * 4;
            let hash = bytes.iter().fold(0x811c_9dc5u32, |hash, &b| {
                (hash ^ b as u32).wrapping_mul(0x0100_0193)
            });
            if snapshot[offset..offset + 4] != hash.to_le_bytes() {
                return Err("invalid GFS2 v4 page digest".into());
            }
        }
    }
    Ok(InspectedSlot {
        version: snapshot[4],
        slot,
        generation,
        entries,
    })
}

fn check_storage_corpus(directory: &Path) -> Result<(), String> {
    let mut compared = 0;
    for item in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let path = item.map_err(|error| error.to_string())?.path();
        if path.extension() != Some(OsStr::new("img")) {
            continue;
        }
        let report = inspect_filesystem_image(&path)?;
        let selected = report
            .valid_slots
            .iter()
            .max_by_key(|slot| (slot.generation, std::cmp::Reverse(slot.slot)));
        let mut observed = match selected {
            Some(slot) => format!("slot={} generation={}\n", slot.slot, slot.generation),
            None => "unavailable\n".into(),
        };
        if let Some(slot) = selected {
            use std::fmt::Write;
            for entry in &slot.entries {
                write!(
                    &mut observed,
                    "{} {} ",
                    if entry.directory { "dir" } else { "file" },
                    entry.path
                )
                .unwrap();
                for byte in &entry.data {
                    write!(&mut observed, "{byte:02x}").unwrap();
                }
                observed.push('\n');
            }
        }
        let expected = fs::read_to_string(path.with_extension("expected"))
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if observed != expected {
            return Err(format!(
                "independent host/guest recovery disagreement: {}",
                path.display()
            ));
        }
        compared += 1;
    }
    if compared == 0 {
        return Err("storage corpus is empty".into());
    }
    println!("STORAGE_HOST_GUEST_AGREEMENT_OK cases={compared}");
    Ok(())
}

fn simulate_torn_write(path: &Path) -> Result<(), String> {
    let mut bytes = fs::read(path).map_err(|error| error.to_string())?;
    let (partition_start, _) = valid_genos_partition(&bytes)?;
    let report = inspect_filesystem_image(path)?;
    let newest = report
        .valid_slots
        .iter()
        .max_by_key(|slot| (slot.generation, std::cmp::Reverse(slot.slot)))
        .ok_or("cannot inject a torn write without a valid generation")?;
    let target = newest.slot ^ 1;
    let source_start = (partition_start + SLOT_OFFSETS[newest.slot]) * 512;
    let target_start = (partition_start + SLOT_OFFSETS[target]) * 512;
    let source = bytes[source_start..source_start + SLOT_BYTES].to_vec();
    bytes[target_start..target_start + SLOT_BYTES].copy_from_slice(&source);
    let target_snapshot = &mut bytes[target_start..target_start + SLOT_BYTES];
    target_snapshot[8..16].copy_from_slice(&(newest.generation + 1).to_le_bytes());
    target_snapshot[SNAPSHOT_CHECKSUM_OFFSET..SNAPSHOT_CHECKSUM_OFFSET + 4].fill(0);
    let checksum = snapshot_checksum(target_snapshot);
    target_snapshot[SNAPSHOT_CHECKSUM_OFFSET..SNAPSHOT_CHECKSUM_OFFSET + 4]
        .copy_from_slice(&checksum.to_le_bytes());
    target_snapshot[SNAPSHOT_HEADER_BYTES + 8] ^= 0x80;
    fs::write(path, bytes).map_err(|error| error.to_string())
}

#[derive(Debug, Eq, PartialEq)]
enum RepairOutcome {
    Healthy,
    Repaired {
        source_slot: usize,
        target_slot: usize,
        generation: u64,
    },
}

fn repair_filesystem_image(path: &Path) -> Result<RepairOutcome, String> {
    repair_filesystem_image_with(path, |_| Ok(()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RepairPoint {
    TempCreated,
    HalfWritten,
    Written,
    Synced,
    Replaced,
    DirectorySynced,
}

fn repair_filesystem_image_with(
    path: &Path,
    checkpoint: impl FnMut(RepairPoint) -> Result<(), String>,
) -> Result<RepairOutcome, String> {
    let mut bytes = fs::read(path).map_err(|error| error.to_string())?;
    let (partition_start, _) = valid_genos_partition(&bytes)?;
    let report = inspect_filesystem_bytes(&bytes)?;
    match report.valid_slots.len() {
        2 => return Ok(RepairOutcome::Healthy),
        1 => {}
        _ => {
            return Err(
                "refusing repair: no valid GenOS snapshot exists to use as a trusted source"
                    .to_string(),
            );
        }
    }

    let source = &report.valid_slots[0];
    let target_slot = source.slot ^ 1;
    let source_start = (partition_start + SLOT_OFFSETS[source.slot]) * 512;
    let target_start = (partition_start + SLOT_OFFSETS[target_slot]) * 512;
    let source_snapshot = bytes[source_start..source_start + SLOT_BYTES].to_vec();
    bytes[target_start..target_start + SLOT_BYTES].copy_from_slice(&source_snapshot);
    if source_snapshot[4..6] == 4u16.to_le_bytes() {
        // Copy only the recovered payload, never unused sectors of old files.
        let length: usize = source.entries.iter().map(|entry| entry.data.len()).sum();
        let from = (partition_start + 81 + source.slot * 4096) * 512;
        let to = (partition_start + 81 + target_slot * 4096) * 512;
        bytes.copy_within(from..from + length, to);
    }
    let repaired = &mut bytes[target_start..target_start + SLOT_BYTES];
    let generation = source
        .generation
        .checked_add(1)
        .ok_or("refusing repair: snapshot generation is exhausted")?;
    repaired[8..16].copy_from_slice(&generation.to_le_bytes());
    repaired[SNAPSHOT_CHECKSUM_OFFSET..SNAPSHOT_CHECKSUM_OFFSET + 4].fill(0);
    let checksum = snapshot_checksum(repaired);
    repaired[SNAPSHOT_CHECKSUM_OFFSET..SNAPSHOT_CHECKSUM_OFFSET + 4]
        .copy_from_slice(&checksum.to_le_bytes());

    let verified = inspect_filesystem_bytes(&bytes)?;
    if verified.valid_slots.len() != 2 || !verified.invalid_slots.is_empty() {
        return Err("repair verification failed; image was not reported healthy".to_string());
    }
    publish_repaired_image(path, &bytes, checkpoint)?;
    Ok(RepairOutcome::Repaired {
        source_slot: source.slot,
        target_slot,
        generation,
    })
}

fn publish_repaired_image(
    path: &Path,
    bytes: &[u8],
    mut checkpoint: impl FnMut(RepairPoint) -> Result<(), String>,
) -> Result<(), String> {
    // Repair operates on an offline, exclusively owned image. Truncating the
    // original would expose both trusted slots to a short write or host crash.
    // Publish a separately synced complete image by same-directory rename.
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let temporary = parent.join(format!(".genos-repair-{}-{nonce}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let permissions = fs::metadata(path)
            .map_err(|error| error.to_string())?
            .permissions();
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        checkpoint(RepairPoint::TempCreated)?;
        output
            .set_permissions(permissions)
            .map_err(|error| error.to_string())?;
        let half = bytes.len() / 2;
        output
            .write_all(&bytes[..half])
            .map_err(|error| error.to_string())?;
        checkpoint(RepairPoint::HalfWritten)?;
        output
            .write_all(&bytes[half..])
            .map_err(|error| error.to_string())?;
        checkpoint(RepairPoint::Written)?;
        output.sync_all().map_err(|error| error.to_string())?;
        checkpoint(RepairPoint::Synced)?;
        drop(output);
        let verified = inspect_filesystem_image(&temporary)?;
        if verified.valid_slots.len() != 2 || !verified.invalid_slots.is_empty() {
            return Err("repair temporary image failed readback".into());
        }
        fs::rename(&temporary, path).map_err(|error| error.to_string())?;
        checkpoint(RepairPoint::Replaced)?;
        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| error.to_string())?;
        checkpoint(RepairPoint::DirectorySynced)
    })();
    // After rename this name is absent; otherwise a failed preparation is
    // disposable. Never unlink or truncate the original path on failure.
    let _ = fs::remove_file(temporary);
    result
}

fn ensure_failure_image() -> Result<(), String> {
    write_partitioned_image(Path::new(FAILURE_DATA_IMAGE), true)
}

fn create_read_only_recovery_image() -> Result<(), String> {
    fs::copy(TEST_DATA_IMAGE, READ_ONLY_DATA_IMAGE)
        .map_err(|error| format!("failed to create read-only recovery image: {error}"))?;
    let mut bytes = fs::read(READ_ONLY_DATA_IMAGE).map_err(|error| error.to_string())?;
    if bytes.len() < 512 || bytes[510..512] != [0x55, 0xaa] {
        return Err("cannot mark read-only recovery image: invalid MBR".to_string());
    }
    let entry = (0..4)
        .map(|index| 446 + index * 16)
        .find(|offset| bytes[*offset + 4] == PARTITION_TYPE_GENOS)
        .ok_or("cannot mark read-only recovery image: GenOS partition not found")?;
    bytes[entry + 4] = PARTITION_TYPE_GENOS_READ_ONLY;
    fs::write(READ_ONLY_DATA_IMAGE, bytes).map_err(|error| error.to_string())
}

fn snapshot_checksum(bytes: &[u8]) -> u32 {
    let mut checksum = 0x811c_9dc5u32;
    for (index, byte) in bytes.iter().enumerate() {
        checksum ^= if (SNAPSHOT_CHECKSUM_OFFSET..SNAPSHOT_CHECKSUM_OFFSET + 4).contains(&index) {
            0
        } else {
            *byte as u32
        };
        checksum = checksum.wrapping_mul(0x0100_0193);
    }
    checksum
}

fn find_ovmf_code() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("GENOS_OVMF_CODE") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path).ok_or_else(|| {
            "GENOS_OVMF_CODE must name a readable x86_64 OVMF/EDK2 firmware file".to_string()
        });
    }
    select_ovmf_code(OVMF_CANDIDATES.iter().map(PathBuf::from)).ok_or_else(|| {
        "could not find OVMF/EDK2 x86_64 firmware; install QEMU/OVMF or set GENOS_OVMF_CODE"
            .to_string()
    })
}

const OVMF_CANDIDATES: &[&str] = &[
    "/opt/homebrew/share/qemu/edk2-x86_64-code.fd",
    "/usr/local/share/qemu/edk2-x86_64-code.fd",
    "/usr/share/OVMF/OVMF_CODE.fd",
    "/usr/share/OVMF/OVMF_CODE_4M.fd",
    "/usr/share/edk2/x64/OVMF_CODE.fd",
    "/usr/share/qemu/OVMF.fd",
];

fn select_ovmf_code(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_smoke_waits_for_request_on_an_accepted_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let sender = thread::spawn(move || {
            let mut client = TcpStream::connect(address).unwrap();
            thread::sleep(Duration::from_millis(75));
            client.write_all(NETWORK_SMOKE_HTTP_REQUEST).unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut accepted = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("accept failed: {error}"),
            }
        };
        assert!(read_network_smoke_http_request(&mut accepted).unwrap());
        sender.join().unwrap();
    }

    #[test]
    fn corrupt_user_volume_is_never_silently_reformatted() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = env::temp_dir().join(format!(
            "genos-corrupt-volume-{}-{nonce}.img",
            std::process::id()
        ));
        fs::write(&path, b"irreplaceable user data").unwrap();
        assert!(ensure_partitioned_image(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"irreplaceable user data");
        fs::remove_file(path).unwrap();
        assert_ne!(DATA_IMAGE, TEST_DATA_IMAGE);
    }

    #[test]
    fn clean_preserves_the_user_volume() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("genos-clean-{}-{nonce}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("genos-data.img"), b"keep my files").unwrap();
        fs::write(directory.join("genos.img"), b"generated boot image").unwrap();
        fs::create_dir(directory.join("generated")).unwrap();
        clean_generated_files(&directory).unwrap();
        assert_eq!(
            fs::read(directory.join("genos-data.img")).unwrap(),
            b"keep my files"
        );
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn ovmf_search_has_known_names() {
        assert!(OVMF_CANDIDATES.contains(&"/opt/homebrew/share/qemu/edk2-x86_64-code.fd"));
        assert!(OVMF_CANDIDATES.contains(&"/usr/share/OVMF/OVMF_CODE_4M.fd"));
        // Host tests must not depend on an emulator being installed. Exercise
        // selection with a known repository file and reject directories.
        let existing = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert_eq!(
            select_ovmf_code([existing.parent().unwrap().to_path_buf(), existing.clone()]),
            Some(existing)
        );
        assert_eq!(select_ovmf_code([]), None);
    }

    #[test]
    fn desktop_shell_does_not_complete_runtime_requests() {
        let shell = include_str!("../../../kernel/src/shell.rs");
        let display = include_str!("../../../kernel/src/display/manager.rs");
        let runtime = include_str!("../../../kernel/src/runtime.rs");
        for operation in [
            "complete_process_launch",
            "complete_file_open",
            "complete_file_read",
            "complete_file_write",
            "complete_file_truncate",
            "complete_directory_read",
            "complete_directory_create",
            "complete_path_remove",
            "vfs_request_active",
        ] {
            assert!(
                !shell.contains(operation),
                "{operation} leaked into shell.rs"
            );
            assert!(
                !display.contains(operation),
                "{operation} leaked into DisplayManager"
            );
            assert!(
                runtime.contains(operation),
                "{operation} missing from runtime.rs"
            );
        }
    }

    #[test]
    fn canceled_async_work_is_gated_before_external_mutation() {
        let runtime = include_str!("../../../kernel/src/runtime.rs");
        let userspace = include_str!("../../../kernel/src/userspace.rs");
        let vfs_start = runtime
            .find("fn complete_vfs_request")
            .expect("runtime VFS completion exists");
        let vfs_end = runtime[vfs_start..]
            .find("fn allocate_process_task_id")
            .map(|offset| vfs_start + offset)
            .expect("runtime VFS completion is bounded");
        let vfs_completion = &runtime[vfs_start..vfs_end];
        let active_gate = vfs_completion
            .find("if !self.services.backend_mut().vfs_request_active(request)")
            .expect("stale VFS gate exists");
        let mutation_dispatch = vfs_completion
            .find("let completion = match request")
            .expect("VFS mutation dispatch exists");
        assert!(active_gate < mutation_dispatch);

        let lifecycle_start = runtime
            .find("fn complete_lifecycle_request")
            .expect("runtime lifecycle completion exists");
        let lifecycle_end = runtime[lifecycle_start..]
            .find("fn complete_vfs_request")
            .map(|offset| lifecycle_start + offset)
            .expect("runtime lifecycle completion is bounded");
        let lifecycle_completion = &runtime[lifecycle_start..lifecycle_end];
        assert!(
            lifecycle_completion
                .find("lifecycle_request_active")
                .expect("stale lifecycle gate exists")
                < lifecycle_completion
                    .find("allocate_process_task_id")
                    .expect("process allocation exists")
        );

        for request in [
            "NamespaceMutationRequest",
            "DirectoryReadRequest",
            "FileOpenRequest",
            "FileReadRequest",
            "FileWriteRequest",
            "FileTruncateRequest",
        ] {
            let declaration = userspace
                .find(&format!("pub struct {request}"))
                .unwrap_or_else(|| panic!("{request} declaration exists"));
            assert!(userspace[declaration..].starts_with(&format!(
                "pub struct {request} {{\n    pub request_id: u64,"
            )));
        }
        assert!(userspace.contains("pending.request_id == request.request_id"));
    }

    #[test]
    fn every_supervisor_terminal_path_uses_the_same_cleanup() {
        let userspace = include_str!("../../../kernel/src/userspace.rs");
        let lifecycle = include_str!("../../../kernel/src/userspace_lifecycle.rs");
        let state = include_str!("../../../kernel/src/userspace_state.rs");
        let terminal = lifecycle
            .find("fn complete_terminal")
            .expect("terminal completion exists");
        let cleanup = lifecycle
            .find("fn terminate_process_at")
            .expect("central termination exists");
        let external_kill = lifecycle.find("pub fn kill").expect("external kill exists");
        assert!(lifecycle[terminal..cleanup].contains("terminate_process_at"));
        assert!(lifecycle[external_kill..].contains("terminate_process_at"));
        assert!(lifecycle[cleanup..].contains("cleanup_supervised_children"));
        assert!(state.contains("self.process.console_handle = 0"));
        assert!(state.contains("self.process.lifecycle_handle = 0"));
        assert!(userspace.contains("USER_SUPERVISOR_NO_STALE_TASKS_OK"));
        assert!(userspace.contains("USER_SUPERVISOR_PENDING_CANCEL_OK"));
    }

    #[test]
    fn runtime_failure_and_generation_proofs_are_required_at_boot() {
        let main = include_str!("../../../kernel/src/main.rs");
        let userspace = include_str!("../../../kernel/src/userspace.rs");
        assert!(main.contains("run_transactional_rollback_probe"));
        assert!(main.contains("run_process_generation_stress_probe"));
        assert!(userspace.contains("const LAUNCHES: usize = 257"));
        assert!(userspace.contains("USER_ROLLBACK_COPYOUT_OK"));
        assert!(userspace.contains("USER_STALE_PROCESS_HANDLE_REJECTED_OK"));
    }

    #[test]
    fn console_transcript_uses_real_ring3_input_and_output() {
        let runtime = include_str!("../../../kernel/src/runtime.rs");
        assert!(runtime.contains("InputEvent::Key(KeyEvent::Char(byte))"));
        assert!(runtime.contains("InputEvent::Key(KeyEvent::Enter)"));
        assert!(runtime.contains("ConsoleUpdate::Write"));
        assert!(runtime.contains("echo qemu-console"));
        assert!(runtime.contains("USER_CONSOLE_TRANSCRIPT_OK commands=2"));
    }

    #[test]
    fn persistent_image_decoder_checks_payload_and_checksum() {
        let payload = b"GenOS persistent storage survived a reboot.";
        let mut bytes = vec![0u8; SLOT_BYTES];
        bytes[..4].copy_from_slice(b"GFS2");
        bytes[4..6].copy_from_slice(&3u16.to_le_bytes());
        bytes[6] = 1;
        bytes[7] = 0xa5;
        bytes[8..16].copy_from_slice(&1u64.to_le_bytes());
        let path = b"/USER/PERSIST.TXT";
        let cursor = SNAPSHOT_HEADER_BYTES;
        bytes[cursor] = path.len() as u8;
        bytes[cursor + 1] = 1;
        bytes[cursor + 2..cursor + 4].copy_from_slice(&(payload.len() as u16).to_le_bytes());
        bytes[cursor + 4..cursor + 4 + path.len()].copy_from_slice(path);
        bytes[cursor + 4 + path.len()..cursor + 4 + path.len() + payload.len()]
            .copy_from_slice(payload);
        let used = cursor + 4 + path.len() + payload.len();
        bytes[16..20].copy_from_slice(&(used as u32).to_le_bytes());
        let checksum = snapshot_checksum(&bytes);
        bytes[SNAPSHOT_CHECKSUM_OFFSET..SNAPSHOT_CHECKSUM_OFFSET + 4]
            .copy_from_slice(&checksum.to_le_bytes());
        let decoded = decode_filesystem_slot(0, &bytes, None).unwrap();
        assert_eq!(decoded.generation, 1);
        assert_eq!(decoded.entries[0].path, "/USER/PERSIST.TXT");
        assert_eq!(decoded.entries[0].data, payload);
        bytes[SNAPSHOT_HEADER_BYTES + 8] ^= 1;
        assert!(decode_filesystem_slot(0, &bytes, None).is_err());
    }

    #[test]
    fn extended_image_repair_copies_and_verifies_external_payload() {
        let mut image = vec![0; DATA_IMAGE_BYTES];
        image[510..512].copy_from_slice(&[0x55, 0xaa]);
        image[450] = PARTITION_TYPE_GENOS;
        image[454..458].copy_from_slice(&(PARTITION_START_LBA as u32).to_le_bytes());
        image[458..462].copy_from_slice(
            &((DATA_IMAGE_BYTES / 512 - PARTITION_START_LBA) as u32).to_le_bytes(),
        );
        let start = (PARTITION_START_LBA + 1) * 512;
        let data = (PARTITION_START_LBA + 81) * 512;
        let value = vec![19u8; 1 << 20];
        image[data..data + value.len()].copy_from_slice(&value);
        let slot = &mut image[start..start + SLOT_BYTES];
        slot[..8].copy_from_slice(b"GFS2\x04\x00\x01\xa5");
        slot[8] = 1;
        slot[16] = 75;
        slot[64] = 7;
        slot[65] = 1;
        slot[68..75].copy_from_slice(b"/USER/A");
        slot[3072..3076].copy_from_slice(&(value.len() as u32).to_le_bytes());
        for (page, bytes) in value.chunks(4096).enumerate() {
            let hash = bytes.iter().fold(0x811c_9dc5u32, |hash, &b| {
                (hash ^ b as u32).wrapping_mul(0x0100_0193)
            });
            slot[4096 + page * 4..4100 + page * 4].copy_from_slice(&hash.to_le_bytes());
        }
        let sum = snapshot_checksum(slot);
        slot[20..24].copy_from_slice(&sum.to_le_bytes());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.img");
        fs::write(&path, &image).unwrap();
        repair_filesystem_image(&path).unwrap();
        let mut repaired = fs::read(&path).unwrap();
        assert_eq!(
            inspect_filesystem_bytes(&repaired)
                .unwrap()
                .valid_slots
                .len(),
            2
        );
        repaired[data + 20] ^= 1;
        let report = inspect_filesystem_bytes(&repaired).unwrap();
        assert_eq!(report.invalid_slots, vec![0]);
        assert_eq!(report.valid_slots[0].entries[0].data, value);
    }

    #[test]
    fn repair_writer_restores_redundancy_without_inventing_data() {
        let directory = env::temp_dir().join(format!("genos-repair-test-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("fixture.img");
        let mut image = vec![0u8; DATA_IMAGE_BYTES];
        let sectors = DATA_IMAGE_BYTES / 512 - PARTITION_START_LBA;
        image[446 + 4] = PARTITION_TYPE_GENOS;
        image[446 + 8..446 + 12].copy_from_slice(&(PARTITION_START_LBA as u32).to_le_bytes());
        image[446 + 12..446 + 16].copy_from_slice(&(sectors as u32).to_le_bytes());
        image[510..512].copy_from_slice(&[0x55, 0xaa]);

        let mut snapshot = vec![0u8; SLOT_BYTES];
        snapshot[..4].copy_from_slice(b"GFS2");
        snapshot[4..6].copy_from_slice(&3u16.to_le_bytes());
        snapshot[6] = 1;
        snapshot[7] = 0xa5;
        snapshot[8..16].copy_from_slice(&41u64.to_le_bytes());
        let path_bytes = b"/USER/REPAIR.TXT";
        let payload = b"trusted payload";
        let cursor = SNAPSHOT_HEADER_BYTES;
        snapshot[cursor] = path_bytes.len() as u8;
        snapshot[cursor + 1] = 1;
        snapshot[cursor + 2..cursor + 4].copy_from_slice(&(payload.len() as u16).to_le_bytes());
        snapshot[cursor + 4..cursor + 4 + path_bytes.len()].copy_from_slice(path_bytes);
        snapshot[cursor + 4 + path_bytes.len()..cursor + 4 + path_bytes.len() + payload.len()]
            .copy_from_slice(payload);
        let used = cursor + 4 + path_bytes.len() + payload.len();
        snapshot[16..20].copy_from_slice(&(used as u32).to_le_bytes());
        let checksum = snapshot_checksum(&snapshot);
        snapshot[SNAPSHOT_CHECKSUM_OFFSET..SNAPSHOT_CHECKSUM_OFFSET + 4]
            .copy_from_slice(&checksum.to_le_bytes());
        let slot_start = (PARTITION_START_LBA + SLOT_OFFSETS[0]) * 512;
        image[slot_start..slot_start + SLOT_BYTES].copy_from_slice(&snapshot);
        fs::write(&path, &image).unwrap();
        let expected_path = path.with_extension("expected");
        assert!(
            check_storage_corpus(&directory).is_err(),
            "missing guest result must fail"
        );
        let expected = format!(
            "slot=0 generation=41\nfile /USER/REPAIR.TXT {}\n",
            payload
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        fs::write(&expected_path, &expected).unwrap();
        check_storage_corpus(&directory).unwrap();
        for wrong in [
            expected.replace("41", "40"),
            expected.replace("747275", "ffffff"),
            expected.replace("slot=0", "slot=1"),
        ] {
            fs::write(&expected_path, wrong).unwrap();
            assert!(
                check_storage_corpus(&directory).is_err(),
                "forged guest evidence must fail"
            );
            assert_eq!(fs::read(&path).unwrap(), image, "checker is read-only");
        }

        for fault in [
            RepairPoint::TempCreated,
            RepairPoint::HalfWritten,
            RepairPoint::Written,
            RepairPoint::Synced,
            RepairPoint::Replaced,
            RepairPoint::DirectorySynced,
        ] {
            fs::write(&path, &image).unwrap();
            for _ in 0..2 {
                let before = fs::read(&path).unwrap();
                let outcome = repair_filesystem_image_with(&path, |point| {
                    if point == fault {
                        Err("injected host repair failure".into())
                    } else {
                        Ok(())
                    }
                });
                let after = fs::read(&path).unwrap();
                let report = inspect_filesystem_image(&path).unwrap();
                assert!(!report.valid_slots.is_empty());
                assert_eq!(report.valid_slots[0].entries[0].data, payload);
                if matches!(fault, RepairPoint::Replaced | RepairPoint::DirectorySynced) {
                    assert_eq!(report.valid_slots.len(), 2);
                    assert!(outcome.is_err() || outcome == Ok(RepairOutcome::Healthy));
                } else {
                    assert!(outcome.is_err());
                    assert_eq!(after, before, "{fault:?} must preserve the original image");
                }
            }
        }
        fs::write(&path, &image).unwrap();

        assert_eq!(
            repair_filesystem_image(&path).unwrap(),
            RepairOutcome::Repaired {
                source_slot: 0,
                target_slot: 1,
                generation: 42,
            }
        );
        let report = inspect_filesystem_image(&path).unwrap();
        assert_eq!(report.valid_slots.len(), 2);
        assert_eq!(report.valid_slots[1].entries[0].data, payload);
        assert_eq!(repair_filesystem_image(&path), Ok(RepairOutcome::Healthy));

        let mut exhausted = image.clone();
        exhausted[slot_start + 8..slot_start + 16].copy_from_slice(&u64::MAX.to_le_bytes());
        let sum = snapshot_checksum(&exhausted[slot_start..slot_start + SLOT_BYTES]);
        exhausted[slot_start + 20..slot_start + 24].copy_from_slice(&sum.to_le_bytes());
        fs::write(&path, &exhausted).unwrap();
        assert!(repair_filesystem_image(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), exhausted);

        image[slot_start..slot_start + SLOT_BYTES].fill(0x5a);
        let other_start = (PARTITION_START_LBA + SLOT_OFFSETS[1]) * 512;
        image[other_start..other_start + SLOT_BYTES].fill(0x5a);
        fs::write(&path, &image).unwrap();
        let before = fs::read(&path).unwrap();
        assert!(repair_filesystem_image(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn mbr_partition_decoder_rejects_missing_and_out_of_bounds_ranges() {
        let mut bytes = vec![0u8; DATA_IMAGE_BYTES];
        assert!(valid_genos_partition(&bytes).is_err());
        bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
        bytes[446 + 4] = PARTITION_TYPE_GENOS;
        bytes[446 + 8..446 + 12].copy_from_slice(&(PARTITION_START_LBA as u32).to_le_bytes());
        bytes[446 + 12..446 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(valid_genos_partition(&bytes).is_err());
        let sectors = DATA_IMAGE_BYTES / 512 - PARTITION_START_LBA;
        bytes[446 + 12..446 + 16].copy_from_slice(&(sectors as u32).to_le_bytes());
        assert_eq!(
            valid_genos_partition(&bytes),
            Ok((PARTITION_START_LBA, sectors))
        );
    }

    #[test]
    fn storage_harness_covers_recovery_failure_and_ramfs_separation() {
        let xtask = concat!(
            include_str!("main.rs"),
            include_str!("evidence_contract.rs")
        );
        let storage = include_str!("../../../kernel/src/storage.rs");
        assert!(xtask.contains("simulate_torn_write"));
        assert!(xtask.contains("inspect_filesystem_image"));
        assert!(xtask.contains("genos-data-corrupt.img"));
        assert!(storage.contains("newest_valid_slot"));
        assert!(storage.contains("PERSISTENT_STORAGE_RECOVERED_TORN_WRITE"));
        assert!(storage.contains("PERSISTENT_STORAGE_UNAVAILABLE"));
        assert!(storage.contains("RAMFS_TEMP_CLEAN_OK"));
        assert!(storage.contains("PARTITION_DISCOVERED"));
        assert!(storage.contains("BLOCK_CACHE_READY"));
        assert!(storage.contains("PERSISTENT_COMMIT_OK"));
        assert!(storage.contains("discover_pci_ide_controller"));
    }

    #[test]
    fn network_harness_covers_real_protocols_and_bounded_failure() {
        let xtask = concat!(
            include_str!("main.rs"),
            include_str!("evidence_contract.rs")
        );
        let driver = include_str!("../../../kernel/src/network.rs");
        let device = concat!(
            include_str!("../../../kernel/src/network_device.rs"),
            include_str!("../../../kernel/src/virtio_profile.rs")
        );
        let protocol = include_str!("../../../kernel/src/net.rs");
        let runtime = include_str!("../../../kernel/src/runtime.rs");
        let userspace = include_str!("../../../kernel/src/userspace.rs");
        let abi = include_str!("../../../crates/abi/src/lib.rs");
        let shell = include_str!("../../../userspace/shell/src/main.rs");
        assert!(xtask.contains("virtio-net-pci"));
        assert!(xtask.contains("disable-legacy=on"));
        assert!(!reference_vm::profile()
            .unwrap()
            .get("network_device")
            .contains("ne2k"));
        assert!(xtask.contains("TcpListener::bind"));
        assert!(xtask.contains("hostfwd=tcp:127.0.0.1"));
        assert!(xtask.contains("TcpStream::connect_timeout"));
        assert!(xtask.contains("TCP_PASSIVE_HANDSHAKE_OK"));
        assert!(xtask.contains("USER_SOCKET_PASSIVE_ACCEPT_READY"));
        assert!(xtask.contains("GENOS_PING"));
        assert!(xtask.contains("GENOS_PONG"));
        assert!(xtask.contains("Shutdown::Write"));
        assert!(xtask.contains("TCP_PASSIVE_STREAM_RX_OK"));
        assert!(xtask.contains("TCP_PASSIVE_STREAM_TX_OK"));
        assert!(xtask.contains("TCP_PASSIVE_STREAM_FIN_OK"));
        assert!(xtask.contains("USER_SOCKET_PASSIVE_STREAM_READY"));
        assert!(xtask.contains("USER_SOCKET_PASSIVE_CONCURRENT_READY streams=2"));
        assert!(xtask.contains("network-test-faults"));
        assert!(xtask.contains("verify_production_fault_hooks_absent"));
        assert!(xtask.contains("TCP_FAULT_DATA_DROP_INJECTED"));
        assert!(xtask.contains("TCP_FAULT_REORDER_RELEASED"));
        assert!(xtask.contains("NETWORK_REGRESSION_BUDGET_OK"));
        assert!(xtask.contains("TCP_STREAM_LARGE_READY"));
        assert!(xtask.contains("TCP_CONGESTION_CONTROL_READY"));
        assert!(xtask.contains("GENOS_PING_STREAM_7"));
        assert!(xtask.contains("GENOS_PING_A"));
        assert!(xtask.contains("GENOS_PING_B"));
        assert!(xtask.contains("Barrier::new(2)"));
        assert!(xtask.contains("USER_HTTP_REQUEST_OK"));
        assert!(driver.contains("PacketOwner"));
        assert!(driver.contains("NetworkDevice"));
        assert!(driver.contains("const RETRIES: usize = 3"));
        assert!(driver.contains("dhcp_attempt"));
        assert!(driver.contains("resolve_arp"));
        assert!(driver.contains("start_udp_async"));
        assert!(driver.contains("poll_udp_async"));
        assert!(driver.contains("start_tcp_async"));
        assert!(driver.contains("poll_tcp_async"));
        assert!(driver.contains("poll_tcp_passive"));
        assert!(driver.contains("poll_tcp_passive_stream"));
        assert!(driver.contains("start_tcp_passive_stream_send"));
        assert!(driver.contains("PASSIVE_TCP_STREAM_IDLE_TICKS"));
        assert!(driver.contains("PASSIVE_TCP_HANDSHAKE_SLOTS: usize = 4"));
        assert!(driver.contains("PASSIVE_TCP_STREAM_SLOTS: usize = 4"));
        assert!(driver.contains("PASSIVE_TCP_MAX_CWND: usize = PASSIVE_TCP_MSS * 8"));
        assert!(driver.contains("tcp_congestion_events"));
        assert!(driver.contains("TCP_CONGESTION_BACKOFF"));
        assert!(driver.contains("pump_passive_rx"));
        assert!(driver.contains("deferred: kernel::tcp_reassembly::TcpReassembly"));
        let reassembly = include_str!("../../../kernel/src/tcp_reassembly.rs");
        assert!(reassembly.contains("PAYLOAD_CAPACITY: usize = 128"));
        assert!(reassembly.contains("RECEIVE_WINDOW: u32 = 256"));
        assert!(reassembly.contains("pub fn contiguous_end"));
        assert!(reassembly.contains("pub fn drain_prefix"));
        assert!(driver.contains("receive_window"));
        assert!(driver.contains("tcp_retransmissions"));
        assert!(driver.contains("ASYNC_UDP_RX_POLLS_PER_TICK"));
        assert!(driver.contains("ASYNC_TCP_RX_POLLS_PER_TICK"));
        assert!(driver.contains("NETWORK_ICMP_ECHO_OK"));
        assert!(device.contains("VIRTIO_F_VERSION_1"));
        let pci = include_str!("../../../kernel/src/virtio_pci.rs");
        let bus = include_str!("../../../kernel/src/virtio_bus.rs");
        assert!(pci.contains("VIRTIO_PCI_CAP_COMMON_CFG"));
        assert!(pci.contains("pub fn admit("));
        assert!(pci.contains("pub fn probe_bars("));
        assert!(pci.contains("pub unsafe fn identity_span("));
        assert!(device.contains("crate::virtio_bus::admit("));
        assert!(bus.contains("virtio_pci::admit("));
        assert!(device.contains("PermanentDma<VirtioDmaMemory>"));
        assert!(device.contains("dma: DmaClaim<VirtioDmaMemory>"));
        assert!(device.contains("VIRTIO_NET_MSIX_READY"));
        assert!(device.contains("record_virtio_interrupt"));
        assert!(device.contains("VIRTIO_RECOVERY_POLL_INTERVAL"));
        assert!(device.contains("ne2000-pio-legacy-fallback"));
        assert!(protocol.contains("transport_checksum_valid"));
        assert!(protocol.contains("parse_arp_reply"));
        assert!(protocol.contains("passive_tcp_handshake_requires_exact_bounded_packets"));
        assert!(protocol.contains("malformed_packets_are_rejected_without_indexing_past_bounds"));
        assert!(driver.contains("PASSIVE_TCP_PER_OWNER_BUDGET: usize = 2"));
        assert_eq!(
            driver
                .matches("self.passive_owner_count(owner) >= PASSIVE_TCP_PER_OWNER_BUDGET")
                .count(),
            2
        );
        assert!(driver.contains("TCP_PASSIVE_OWNER_BUDGET_REFUSED"));
        assert!(runtime.contains("slot: listener.owner_slot"));
        assert!(runtime.contains("incarnation: listener.owner_instance"));
        assert!(userspace.contains("SOCKET_WAIT_WAKE_BUDGET: usize = 2"));
        let cpu_local = include_str!("../../../kernel/src/cpu_local.rs");
        assert!(userspace.contains("schedule: CpuScheduler<MAX_ASYNC_PROCESSES>"));
        assert!(userspace.contains("self.schedule.wait_scan()"));
        assert!(userspace.contains("self.schedule.wait_selected(index)"));
        assert!(cpu_local.contains("wait: RoundRobin<N>"));
        assert!(cpu_local.contains("self.wait.scan()"));
        assert!(cpu_local.contains("self.wait.selected(index)"));
        assert!(userspace.contains("BlockReason::Socket"));
        assert!(abi.contains("USER_ABI_VERSION: u64 = 19"));
        assert!(abi.contains("USER_SYSCALL_SOCKET_WAIT: u64 = 48"));
        assert!(abi.contains("USER_SOCKET_WAIT_MAX_TICKS: u64 = 10_000"));
        assert!(shell.contains("runtime::udp_exchange"));
        assert!(shell.contains("runtime::tcp_exchange"));
        assert!(shell.contains("runtime::socket_receive"));
        assert!(shell.contains("asynchronous UDP socket ready"));
        assert!(shell.contains("asynchronous TCP socket ready"));
        assert!(shell.contains("passive TCP accept ready"));
        assert!(shell.contains("passive TCP stream ready"));
        assert!(shell.contains("concurrent passive TCP streams ready"));
        assert!(shell.contains("runtime::socket_wait"));
        assert!(shell.contains("socket readiness wait ready"));
        assert!(shell.contains("network diagnostics ready"));
    }

    #[test]
    fn process_state_and_headless_boot_have_single_owners() {
        let tasks = include_str!("../../../kernel/src/tasks.rs");
        let userspace = include_str!("../../../kernel/src/userspace.rs");
        let display = include_str!("../../../kernel/src/display/manager.rs");
        let main = include_str!("../../../kernel/src/main.rs");

        for removed in [
            "pub fn reserve_user",
            "pub fn bind_user_runtime",
            "pub fn update_user",
        ] {
            assert!(
                !tasks.contains(removed),
                "duplicate lifecycle API remains: {removed}"
            );
        }
        assert!(userspace.contains("pub fn append_task_snapshots"));
        assert!(userspace.contains("pub fn task_snapshots_match"));
        assert!(display.contains("TaskSnapshotSet"));
        assert!(!display.contains("TaskRegistry"));

        let headless = main.find("run_headless_boot_probe").unwrap();
        let terminal = main.find("SERVER_TERMINAL_READY").unwrap();
        assert!(headless < terminal);
        assert!(!main.contains("FramebufferDevice::"));
    }
}
