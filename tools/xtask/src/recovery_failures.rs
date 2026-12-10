//! Normal-kernel failure acceptance. Only the disposable boot image is patched.
use super::*;

const NESTING_READY: &str = "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5";
const ENTRY_READY: &str = "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated";

// Fail the third guest flush (snapshot publication), after invalidation and
// payload flushes. Retained beside the run manifest for deterministic replay.
const FLUSH_FAILURE: &str = "[set-state]\nevent = \"flush_to_disk\"\nstate = \"1\"\nnew_state = \"2\"\n\n[set-state]\nevent = \"flush_to_disk\"\nstate = \"2\"\nnew_state = \"3\"\n\n[inject-error]\nevent = \"flush_to_disk\"\nstate = \"3\"\nerrno = \"5\"\nonce = \"on\"\nimmediately = \"off\"\n";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    ShellFault,
    MissingDisk,
    FailedFlush,
}

pub fn run() -> Result<(), String> {
    let commit = reference_vm::clean_source()?;
    // Always restore the ordinary image, including after a failed assertion.
    let result = [Case::ShellFault, Case::MissingDisk, Case::FailedFlush]
        .into_iter()
        .try_for_each(|case| run_case(case, &commit));
    let restored = create_image_for(BuildMode::Normal);
    result.and(restored)?;
    if reference_vm::clean_source()? != commit {
        return Err("source changed during session failure acceptance".into());
    }
    Ok(())
}

fn number(bytes: &[u8], offset: usize, count: usize) -> Result<u64, String> {
    let end = offset.checked_add(count).ok_or("fixture offset overflow")?;
    let slice = bytes.get(offset..end).ok_or("truncated fixture")?;
    let mut value = [0; 8];
    value[..count].copy_from_slice(slice);
    Ok(u64::from_le_bytes(value))
}

/// Replace exactly the file-backed entry instruction, preserving ELF admission.
fn fault_elf(elf: &mut [u8]) -> Result<u64, String> {
    if elf.get(..7) != Some(b"\x7fELF\x02\x01\x01") || number(elf, 54, 2)? != 56 {
        return Err("fixture requires ELF64 little-endian program headers".into());
    }
    let entry = number(elf, 24, 8)?;
    let table = usize::try_from(number(elf, 32, 8)?).map_err(|e| e.to_string())?;
    let count = number(elf, 56, 2)? as usize;
    if count > 32 {
        return Err("fixture program-header budget exceeded".into());
    }
    let mut target = None;
    for index in 0..count {
        let header = table
            .checked_add(index * 56)
            .ok_or("fixture header overflow")?;
        if number(elf, header, 4)? != 1 || number(elf, header + 4, 4)? != 5 {
            continue;
        }
        let address = number(elf, header + 16, 8)?;
        let size = number(elf, header + 32, 8)?;
        let Some(relative) = entry.checked_sub(address) else {
            continue;
        };
        if relative.checked_add(2).is_none_or(|end| end > size) {
            continue;
        }
        let offset = number(elf, header + 8, 8)?
            .checked_add(relative)
            .and_then(|offset| usize::try_from(offset).ok())
            .ok_or("fixture entry offset overflow")?;
        if target.replace(offset).is_some() {
            return Err("ambiguous fixture entry".into());
        }
    }
    let offset = target.ok_or("fixture entry is not file-backed RX code")?;
    elf.get_mut(offset..offset.checked_add(2).ok_or("fixture entry overflow")?)
        .ok_or("truncated fixture entry")?
        .copy_from_slice(&[0x0f, 0x0b]); // UD2, executed by the real Ring 3 shell.
    Ok(entry)
}

fn fixture(bytes: &[u8], challenge: &str, case: Case) -> Result<(Vec<u8>, u64), String> {
    if bytes.get(..4) != Some(b"GRD1") {
        return Err("invalid initrd fixture".into());
    }
    let count = number(bytes, 4, 4)? as usize;
    if count > 32 {
        return Err("initrd fixture budget exceeded".into());
    }
    let mut output = bytes[..8].to_vec();
    let mut position = 8;
    let mut shell = 0;
    let mut readme = 0;
    let mut entry = 0;
    for _ in 0..count {
        let name_len = number(bytes, position, 2)? as usize;
        let data_len = number(bytes, position + 2, 4)? as usize;
        position += 6;
        let name = bytes
            .get(position..position + name_len)
            .ok_or("truncated name")?;
        position += name_len;
        let end = position
            .checked_add(data_len)
            .ok_or("initrd offset overflow")?;
        let mut data = bytes.get(position..end).ok_or("truncated file")?.to_vec();
        position = end;
        if name == b"SHELL.ELF" {
            shell += 1;
            if case == Case::ShellFault {
                entry = fault_elf(&mut data)?;
            }
        }
        if name == b"README.TXT" {
            readme += 1;
            data = challenge.as_bytes().to_vec();
        }
        output.extend_from_slice(&(name_len as u16).to_le_bytes());
        output.extend_from_slice(&(data.len() as u32).to_le_bytes());
        output.extend_from_slice(name);
        output.extend_from_slice(&data);
    }
    if position != bytes.len() || shell != 1 || readme != 1 {
        return Err("fixture requires exactly one shell and README with no trailing data".into());
    }
    Ok((output, entry))
}

struct Proof {
    steps: Vec<(String, Vec<String>)>,
    step: usize,
    reply: usize,
    entry: u64,
    case: Case,
}

impl Proof {
    fn new(case: Case, challenge: &str, entry: u64) -> Self {
        let mut boot = vec![
            "BOOT_MODE normal".into(),
            NESTING_READY.into(),
            ENTRY_READY.into(),
        ];
        if case == Case::MissingDisk {
            boot.push("PCI_STORAGE_CONTROLLER_UNAVAILABLE".into());
            boot.push("PERSISTENT_STORAGE_UNAVAILABLE".into());
        }
        if case == Case::FailedFlush {
            boot.push("ATA_COMMAND_ERROR phase=complete status=0x41 error=0x4".into());
            boot.push("PERSISTENT_STORAGE_QUARANTINED outcome=unknown".into());
            boot.push("PERSISTENT_STORAGE_UNAVAILABLE".into());
        }
        boot.push("GENOS_READY".into());
        if case == Case::ShellFault {
            for _ in 0..3 {
                boot.extend(["<shell-ud2>".into(), "SHELL_SESSION_RESTARTED".into()]);
            }
            boot.extend([
                "<shell-ud2>".into(),
                "SHELL_SESSION_RESTART_EXHAUSTED limit=3".into(),
                "RECOVERY_CONSOLE_READY".into(),
            ]);
        } else {
            boot.push("NORMAL_SHELL_READY".into());
        }
        let prefix = if case == Case::ShellFault {
            "recovery>"
        } else {
            "genos>"
        };
        let mut steps = vec![(String::new(), boot)];
        let mut command = |input: &str, replies: &[&str]| {
            let mut lines = vec![format!("{prefix} {input}")];
            lines.extend(replies.iter().map(|line| line.to_string()));
            steps.push((format!("{input}\r"), lines));
        };
        command("cat /README.TXT", &[challenge]);
        command("cat /TMP/SESSION.TXT", &["session-only RAM data"]);
        if case == Case::ShellFault {
            command(
                "status",
                &["recovery view=mounted-ram access=readonly", "state=healthy"],
            );
            command("repair", &["recovery command rejected; type help"]);
            command(
                "export /TMP/SESSION.TXT",
                &[
                    "RECOVERY_EXPORT_BEGIN bytes=21",
                    "hex=73657373696f6e2d6f6e6c792052414d2064617461",
                    "RECOVERY_EXPORT_END",
                ],
            );
            command("help", &["recovery: help status ls cat /PATH export /PATH"]);
        } else {
            command(
                "cat /STORAGE.STATUS",
                if case == Case::FailedFlush {
                    &[
                        "state=readonly",
                        "commit=unknown",
                        "view=last-acknowledged",
                        "recovery=remount",
                    ]
                } else {
                    &["state=error"]
                },
            );
            command(
                "touch /USER/DENIED.TXT",
                &["file change denied; use /USER/FILE"],
            );
            command("cat /USER/DENIED.TXT", &["file unavailable"]);
            command("net", &["network unavailable"]);
            command("uname", &["GenOS v0.56 ring3-shell x86_64 ABI 19"]);
        }
        Self {
            steps,
            step: 0,
            reply: 0,
            entry,
            case,
        }
    }

    fn observe(&mut self, line: &str) -> Result<Option<&str>, String> {
        let frame = line.starts_with("EXCEPTION_FRAME");
        if (frame && self.case != Case::ShellFault)
            || (self.case == Case::ShellFault && line == "NORMAL_SHELL_READY")
            || (self.case != Case::ShellFault
                && [
                    "PERSISTENT_STORAGE_CREATED",
                    "PERSISTENT_STORAGE_RESTORED",
                    "PERSISTENT_STORAGE_READY",
                    "PERSISTENT_COMMIT_OK",
                ]
                .iter()
                .any(|marker| line.contains(marker)))
        {
            return Err(format!(
                "unexpected success or fault in failure case: {line}"
            ));
        }
        if ![NESTING_READY, ENTRY_READY].contains(&line)
            && line.contains("EXCEPTION")
            && (!frame || !self.valid_fault(line))
        {
            return Err(format!("unexpected CPU fault: {line}"));
        }
        if [
            "KERNEL PANIC",
            "BOOTLOADER_PANIC",
            "_FAILED",
            "userspace lifecycle error",
        ]
        .iter()
        .chain(normal_boot::FORBIDDEN)
        .any(|marker| line.contains(marker))
        {
            return Err(format!("session failure escaped: {line}"));
        }
        let normalized = if frame { "<shell-ud2>" } else { line };
        let known = self
            .steps
            .iter()
            .any(|(_, lines)| lines.iter().any(|l| l == normalized));
        let expected = self
            .steps
            .get(self.step)
            .and_then(|(_, lines)| lines.get(self.reply));
        if known && expected.map(String::as_str) != Some(normalized) {
            return Err(format!(
                "duplicate or out-of-order session evidence: {line}"
            ));
        }
        if expected.map(String::as_str) == Some(normalized) {
            self.reply += 1;
            if self.reply == self.steps[self.step].1.len() {
                self.step += 1;
                self.reply = 0;
                return Ok(self
                    .steps
                    .get(self.step)
                    .map(|(command, _)| command.as_str()));
            }
        }
        Ok(None)
    }

    fn valid_fault(&self, line: &str) -> bool {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        fields.len() == 10
            && fields[..4] == ["EXCEPTION_FRAME", "vector=6", "cpl=3", "error=0x0"]
            && fields[4] == format!("rip=0x{:x}", self.entry)
            && fields[5] == "cs=0x33"
            && fields[8] == "ss=0x2b"
            && fields[9] == "cr2=0x0"
            && fields[6]
                .strip_prefix("rflags=0x")
                .and_then(|v| u64::from_str_radix(v, 16).ok())
                .is_some()
            && fields[7]
                .strip_prefix("rsp=0x")
                .and_then(|v| u64::from_str_radix(v, 16).ok())
                == Some(0x400000010000)
    }

    fn complete(&self) -> bool {
        self.step == self.steps.len()
    }
}

fn run_case(case: Case, commit: &str) -> Result<(), String> {
    let run_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos()
        .to_string();
    let evidence = PathBuf::from(format!("build/session-failure-evidence/{run_id}/{case:?}"));
    fs::create_dir_all(&evidence).map_err(|e| e.to_string())?;
    let challenge = format!("C4-{run_id}");
    let (bytes, entry) = fixture(
        &fs::read(INITRD).map_err(|e| e.to_string())?,
        &challenge,
        case,
    )?;
    let initrd = evidence.join("fixture.grd");
    fs::write(&initrd, bytes).map_err(|e| e.to_string())?;
    create_image_for(BuildMode::Normal)?;
    let patch_result = run_tool(
        "mcopy",
        [
            "-o",
            "-i",
            IMAGE,
            initrd.to_str().ok_or("invalid fixture path")?,
            "::/EFI/GENOS/INITRD.GRD",
        ],
    );
    let fixture_hash = reference_vm::sha256(&initrd)?;
    fs::remove_file(&initrd).map_err(|e| e.to_string())?;
    patch_result?;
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
            "-net",
            "none",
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
        ));
    if case != Case::MissingDisk {
        let data = Path::new("build/genos-data-session-failure-test.img");
        write_partitioned_image(data, false)?;
        let backing = if case == Case::FailedFlush {
            let config = evidence.join("blkdebug.conf");
            fs::write(&config, FLUSH_FAILURE).map_err(|e| e.to_string())?;
            format!("blkdebug:{}:{}", config.display(), data.display())
        } else {
            data.display().to_string()
        };
        command
            .args([
                "-device",
                reference_vm::profile()?.get("storage_controller"),
                "-drive",
            ])
            .arg(format!(
                "if=none,id=genos-data,format=raw,cache=writeback,file={}",
                backing
            ))
            .args(["-device", reference_vm::profile()?.get("storage_device")]);
    }
    let environment = reference_vm::environment(&firmware)?;
    let mut manifest = format!("status=incomplete\ncommit={commit}\nworking_tree_status={:?}\ncase={case:?}\nchallenge={challenge}\nfixture=README.TXT challenge; SHELL.ELF entry UD2 only for ShellFault\nentry=0x{entry:x}\ninitrd_sha256={}\nfixture_initrd_sha256={fixture_hash}\nimage_sha256={}\ncommand={command:?}\n{}",
        reference_vm::output("git", &["status", "--porcelain"])?, reference_vm::sha256(Path::new(INITRD))?, reference_vm::sha256(Path::new(IMAGE))?, environment.report);
    fs::write(evidence.join("manifest.txt"), &manifest).map_err(|e| e.to_string())?;
    let stderr = File::create(evidence.join("qemu.log")).map_err(|e| e.to_string())?;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut input = child.stdin.take().ok_or("missing failure-test stdin")?;
    let stdout = child.stdout.take().ok_or("missing failure-test stdout")?;
    let (sender, receiver) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let mut proof = Proof::new(case, &challenge, entry);
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut output = String::new();
    let mut settled = None;
    let outcome = (|| {
        while Instant::now() < deadline {
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(Ok(line)) => {
                    output.push_str(&line);
                    output.push('\n');
                    if let Some(next) = proof.observe(&line)? {
                        input
                            .write_all(next.as_bytes())
                            .and_then(|()| input.flush())
                            .map_err(|e| e.to_string())?;
                    }
                    if proof.complete() && settled.is_none() {
                        settled = Some(Instant::now() + Duration::from_millis(500));
                    }
                }
                Ok(Err(error)) => return Err(error.to_string()),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("session serial disconnected".into())
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return Err(format!("session VM exited: {status}"));
            }
            if settled.is_some_and(|at| Instant::now() >= at) {
                return Ok(());
            }
        }
        Err("session failure acceptance timed out".into())
    })();
    let _ = child.kill();
    let _ = child.wait();
    drop(input);
    let _ = reader.join();
    fs::write(evidence.join("serial.log"), output).map_err(|e| e.to_string())?;
    manifest = manifest.replacen(
        "status=incomplete",
        if outcome.is_ok() {
            "status=passed"
        } else {
            "status=failed"
        },
        1,
    );
    manifest.push_str(&format!(
        "outcome={outcome:?}\nserial_sha256={}\nqemu_sha256={}\n",
        reference_vm::sha256(&evidence.join("serial.log"))?,
        reference_vm::sha256(&evidence.join("qemu.log"))?
    ));
    fs::write(evidence.join("manifest.txt"), manifest).map_err(|e| e.to_string())?;
    outcome.map_err(|error| format!("{case:?}: {error}; evidence: {}", evidence.display()))?;
    println!(
        "SESSION_FAILURE_OK case={case:?} evidence={}",
        evidence.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(proof: &Proof) -> Vec<String> {
        proof.steps.iter().flat_map(|(_, replies)| replies.iter()).map(|line| {
            if line == "<shell-ud2>" { format!("EXCEPTION_FRAME vector=6 cpl=3 error=0x0 rip=0x{:x} cs=0x33 rflags=0x202 rsp=0x400000010000 ss=0x2b cr2=0x0", proof.entry) } else { line.clone() }
        }).collect()
    }

    #[test]
    fn every_failure_response_requires_exact_order_and_live_challenge() {
        for case in [Case::ShellFault, Case::MissingDisk, Case::FailedFlush] {
            let lines = valid(&Proof::new(case, "C4-fresh", 0x400000001000));
            let mut proof = Proof::new(case, "C4-fresh", 0x400000001000);
            for line in &lines {
                proof.observe(line).unwrap();
            }
            assert!(proof.complete());
            for index in 0..lines.len() {
                for mutation in 0..3 {
                    let mut altered = lines.clone();
                    match mutation {
                        0 => {
                            altered.remove(index);
                        }
                        1 => altered.insert(index, lines[index].clone()),
                        _ => altered[index] = "forged".into(),
                    }
                    let mut proof = Proof::new(case, "C4-fresh", 0x400000001000);
                    let rejected = altered.iter().any(|line| proof.observe(line).is_err());
                    assert!(rejected || !proof.complete(), "{case:?} {index} {mutation}");
                }
            }
        }
    }

    #[test]
    fn cpu_fault_identity_and_post_completion_faults_are_required() {
        let proof = Proof::new(Case::ShellFault, "fresh", 0x400000001000);
        let frame = valid(&proof)
            .into_iter()
            .find(|l| l.starts_with("EXCEPTION_FRAME"))
            .unwrap();
        for bad in [
            frame.replace("cpl=3", "cpl=0"),
            frame.replace("vector=6", "vector=14"),
            frame.replace("rip=0x400000001000", "rip=0x1"),
            frame.replace("rsp=0x400000010000", "rsp=0x1"),
        ] {
            assert!(Proof::new(Case::ShellFault, "fresh", 0x400000001000)
                .observe(&bad)
                .is_err());
        }
        let mut proof = Proof::new(Case::ShellFault, "fresh", 0x400000001000);
        for line in valid(&proof) {
            proof.observe(&line).unwrap();
        }
        assert!(proof.observe(&frame).is_err());
        assert!(proof.observe("EXCEPTION_FATAL_HALT").is_err());
        for case in [Case::MissingDisk, Case::FailedFlush] {
            for bad in [
                frame.as_str(),
                "PERSISTENT_STORAGE_READY",
                "PERSISTENT_STORAGE_CREATED files=2 generation=1",
                "PERSISTENT_STORAGE_RESTORED generation=1",
                "PERSISTENT_COMMIT_OK generation=1",
            ] {
                assert!(Proof::new(case, "fresh", 0).observe(bad).is_err());
            }
        }
        assert!(Proof::new(Case::ShellFault, "fresh", 0x400000001000)
            .observe("NORMAL_SHELL_READY")
            .is_err());
    }

    #[test]
    fn initrd_fixture_requires_unique_complete_inputs_and_keeps_unrelated_files() {
        fn initrd(files: &[(&str, &[u8])]) -> Vec<u8> {
            let mut bytes = b"GRD1".to_vec();
            bytes.extend_from_slice(&(files.len() as u32).to_le_bytes());
            for (name, data) in files {
                bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
                bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
                bytes.extend_from_slice(name.as_bytes());
                bytes.extend_from_slice(data);
            }
            bytes
        }
        let original = initrd(&[
            ("SHELL.ELF", b"original"),
            ("README.TXT", b"old"),
            ("KEEP", b"keep\0\xff"),
        ]);
        let expected = initrd(&[
            ("SHELL.ELF", b"original"),
            ("README.TXT", b"fresh"),
            ("KEEP", b"keep\0\xff"),
        ]);
        assert_eq!(
            fixture(&original, "fresh", Case::MissingDisk).unwrap(),
            (expected, 0)
        );
        for length in 0..original.len() {
            assert!(fixture(&original[..length], "fresh", Case::MissingDisk).is_err());
        }
        for invalid in [
            initrd(&[("SHELL.ELF", b"original")]),
            initrd(&[
                ("SHELL.ELF", b"original"),
                ("README.TXT", b"a"),
                ("README.TXT", b"b"),
            ]),
            initrd(&[
                ("SHELL.ELF", b"a"),
                ("SHELL.ELF", b"b"),
                ("README.TXT", b"b"),
            ]),
            [original.as_slice(), b"extra"].concat(),
            [b"GRD1".as_slice(), &33u32.to_le_bytes()].concat(),
        ] {
            assert!(fixture(&invalid, "fresh", Case::MissingDisk).is_err());
        }
        assert!(fixture(&original, "fresh", Case::ShellFault).is_err());
    }

    #[test]
    fn elf_fault_fixture_is_exact_bounded_and_preserves_other_bytes() {
        let mut elf = vec![0; 256];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[24..32].copy_from_slice(&0x400000001000u64.to_le_bytes());
        elf[32..40].copy_from_slice(&64u64.to_le_bytes());
        elf[54..56].copy_from_slice(&56u16.to_le_bytes());
        elf[56..58].copy_from_slice(&1u16.to_le_bytes());
        elf[64..68].copy_from_slice(&1u32.to_le_bytes());
        elf[68..72].copy_from_slice(&5u32.to_le_bytes());
        elf[72..80].copy_from_slice(&240u64.to_le_bytes());
        elf[80..88].copy_from_slice(&0x400000001000u64.to_le_bytes());
        elf[96..104].copy_from_slice(&16u64.to_le_bytes());
        let original = elf.clone();
        assert_eq!(fault_elf(&mut elf).unwrap(), 0x400000001000);
        elf[240..242].copy_from_slice(&original[240..242]);
        assert_eq!(elf, original);
        for length in 0..242 {
            assert!(fault_elf(&mut original[..length].to_vec()).is_err());
        }
        elf[56..58].copy_from_slice(&33u16.to_le_bytes());
        assert!(fault_elf(&mut elf).is_err());
        elf = original;
        elf[68..72].copy_from_slice(&7u32.to_le_bytes());
        assert!(fault_elf(&mut elf).is_err());
    }
}
