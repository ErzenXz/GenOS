#!/usr/bin/env python3
"""Exercise native terminal mode changes and real shell exit/fault/kill restoration.

One disposable normal-image fixture adds shell commands using the production ABI.
The kill seam invokes the production process-manager kill only after an accepted
console write. Mode state, serial decoding, input and cleanup are never patched.
"""
from __future__ import annotations

import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import time

from reference_vm import environment
from test_exception_entry import FRAME, firmware_path, replace_once, require_clean_source
from test_session_recovery import BANNER, BOOT_EXCEPTIONS, boot

RAW_BYTES = bytes((27, 3, 13, 10, 0, 127, 255))


def patch_fixture(root: Path) -> str:
    names = ("userspace/shell/src/main.rs", "kernel/src/userspace.rs")
    before = {name: (root / name).read_text() for name in names}
    if any("MODE_KILL_READY" in source for source in before.values()):
        raise ValueError("console mode fixture already installed")
    shell = r'''    if line.starts_with(b"mode-") {
        if runtime::check_compatibility(runtime::ABI_VERSION, runtime::IMAGE_LAYOUT_VERSION, 256) != 0 {
            runtime::exit(245);
        }
        if line == b"mode-get" {
            write_job_result(console, b"MODE_GET=", runtime::console_mode(console, 0, 0), runtime::CONSOLE_LINE_STATUS);
        } else if line == b"mode-noecho" {
            if runtime::console_mode(console, 1, 0) != 0 { runtime::exit(244); }
            let _ = runtime::console_write(console, b"MODE_NOECHO_READY", runtime::CONSOLE_LINE_STATUS);
        } else if line == b"mode-restore" {
            if runtime::console_mode(console, 1, 1) != 0 { runtime::exit(243); }
            let _ = runtime::console_write(console, b"MODE_RESTORED", runtime::CONSOLE_LINE_STATUS);
        } else {
            if runtime::console_mode(console, 1, 2) != 0 { runtime::exit(242); }
            if line == b"mode-raw" {
                let _ = runtime::console_write(console, b"MODE_RAW_READY", runtime::CONSOLE_LINE_STATUS);
                for _ in 0..7 {
                    let event = unsafe { &mut *addr_of_mut!(DATA.event) };
                    if runtime::wait_input(event, runtime::INPUT_MASK_KEYBOARD) != core::mem::size_of::<runtime::UserInputEvent>() as u64
                        || event.kind != runtime::INPUT_KIND_KEY || event.code != runtime::KEY_CHAR {
                        runtime::exit(241);
                    }
                    write_job_result(console, b"MODE_BYTE=", event.value0 as u64, runtime::CONSOLE_LINE_STATUS);
                }
                if runtime::console_mode(console, 1, 1) != 0 { runtime::exit(240); }
                let _ = runtime::console_write(console, b"MODE_RESTORED", runtime::CONSOLE_LINE_STATUS);
            } else if line == b"mode-exit" {
                runtime::exit(0);
            } else if line == b"mode-fault" {
                // SAFETY: deliberate Ring 3 fixture fault; real manager cleanup follows.
                unsafe { core::arch::asm!("ud2", options(noreturn)); }
            } else if line == b"mode-kill" {
                let _ = runtime::console_write(console, b"MODE_KILL_READY", runtime::CONSOLE_LINE_STATUS);
                runtime::exit(239);
            } else { runtime::exit(238); }
        }
        editor.clear_line();
        return;
    }
'''
    after = dict(before)
    anchor = "    let line = &command[..len];\n"
    after[names[0]] = replace_once(before[names[0]], anchor, anchor + shell)
    # Return the real terminal update directly. Falling through would overwrite
    # killed state when the dispatcher assembles its ordinary syscall update.
    anchor = '                    console = Some(ConsoleUpdate::Write { kind, text });\n'
    after[names[1]] = replace_once(before[names[1]], anchor, anchor + '''                    if text.as_str() == "MODE_KILL_READY" {
                        let task_id = managed.task_id;
                        return self.kill(task_id).map(|mut update| {
                            update.console = console;
                            update
                        }).ok();
                    }
''')
    for name in names:
        (root / name).write_text(after[name])
    return "".join("".join(difflib.unified_diff(before[name].splitlines(True),
        after[name].splitlines(True), fromfile="a/" + name, tofile="b/" + name)) for name in names)


class ModeProof:
    def __init__(self, nonce: str):
        if re.fullmatch(r"MODE_[A-Za-z0-9_]+", nonce) is None:
            raise ValueError("invalid mode proof nonce")
        self.nonce = nonce
        self.steps: list[tuple[bytes | None, list[str]]] = [
            (None, ["BOOT_MODE normal", *BOOT_EXCEPTIONS, "PERSISTENT_STORAGE_UNAVAILABLE", "GENOS_READY", "NORMAL_SHELL_READY"])]

        def add(command, replies):
            self.steps.append(((command + "\r").encode() if isinstance(command, str) else command, replies))

        def memory():
            add("mem", ["genos> mem", "@memory", "consistent=yes"])

        def fence(suffix):
            token = nonce + "_" + suffix
            add("echo " + token, ["genos> echo " + token, token])

        memory()
        add("mode-get", ["genos> mode-get", "MODE_GET=1"])
        add("mode-noecho", ["genos> mode-noecho", "MODE_NOECHO_READY"])
        self.hidden_command = "echo " + nonce + "_HIDDEN"
        # ECHO suppresses the typed Enter too: the still-visible prompt and
        # explicit application reply share a line, without the command text.
        add(self.hidden_command, ["genos> " + nonce + "_HIDDEN"])
        add("mode-restore", ["genos> MODE_RESTORED"])
        fence("COOKED")
        add("mode-raw", ["genos> mode-raw", "MODE_RAW_READY"])
        for index, byte in enumerate(RAW_BYTES):
            replies = [f"MODE_BYTE={byte}"]
            if index == len(RAW_BYTES) - 1:
                replies.append("MODE_RESTORED")
            add(bytes((byte,)), replies)
        fence("RAW")
        memory()
        for cause in ("exit", "fault", "kill"):
            replies = ["genos> mode-" + cause]
            if cause == "fault":
                replies.append("@fault")
            replies.append("SHELL_SESSION_RESTARTED")
            # Runtime announces replacement before the terminal backend renders
            # the accepted console record returned with the kill update.
            if cause == "kill":
                replies.append("MODE_KILL_READY")
            replies.append(BANNER)
            add("mode-" + cause, replies)
            add("mode-get", ["genos> mode-get", "MODE_GET=1"])
            fence(cause.upper())
            memory()
        self.reserved = {line for _, replies in self.steps for line in replies if not line.startswith("@")}
        self.step = self.reply = self.faults = 0
        self.baseline = None

    @property
    def complete(self):
        return self.step == len(self.steps)

    def decode_line(self, raw: bytes) -> str:
        if self.step == 0:
            return raw.decode(errors="replace").rstrip("\r\n")
        # Kernel serial output uses LF only. Preserve any echoed CR/control
        # bytes for rejection rather than erasing them as line terminators.
        return raw.removesuffix(b"\n").decode("ascii")

    def observe(self, line: str) -> bytes | None:
        if (self.hidden_command in line or "/> mode-" in line
                or any(token in line for token in ("KERNEL PANIC", "BOOTLOADER_PANIC", "EXCEPTION_FATAL", "_FAILED", "RECOVERY_CONSOLE_READY", "userspace lifecycle error"))):
            raise ValueError("echo leak or unexpected failure: " + line)
        if self.step != 0 and any(ord(char) < 32 or ord(char) > 126 for char in line):
            raise ValueError("unexpected raw-byte echo")
        if self.complete:
            if line in self.reserved or any(token in line for token in ("MODE_", "SHELL_SESSION_", "EXCEPTION", "frames_total=")):
                raise ValueError("proof after completion")
            return None
        expected = self.steps[self.step][1][self.reply]
        if expected.startswith("MODE_BYTE=") and not line:
            raise ValueError("unexpected literal LF echo")
        matched = line == expected
        if expected == "@fault" and line.startswith("EXCEPTION_FRAME"):
            frame = FRAME.fullmatch(line)
            if frame is None:
                raise ValueError("malformed mode-owner fault")
            fields = [int(field, 10 if index < 2 else 16) for index, field in enumerate(frame.groups())]
            vector, cpl, error, rip, cs, _, rsp, ss, _ = fields
            if (vector, cpl, error, cs, ss) != (6, 3, 0, 0x33, 0x2b):
                raise ValueError("mode owner did not execute Ring 3 UD2")
            if not 0x400000003000 <= rip < 0x40000000b000 or not 0x40000000c000 <= rsp <= 0x400000010000:
                raise ValueError("fault outside shell executable/stack")
            self.faults += 1
            matched = True
        if expected == "@memory" and line.startswith("frames_total="):
            match = re.fullmatch(r"frames_total=(\d+) live=(\d+) free=(\d+)", line)
            if match is None:
                raise ValueError("malformed frame accounting")
            current = tuple(map(int, match.groups()))
            if current[0] != current[1] + current[2] or self.baseline is not None and current != self.baseline:
                raise ValueError("mode cleanup frame mismatch")
            self.baseline = current
            matched = True
        if not matched:
            if ((line in self.reserved and not (line == BANNER and self.step == 0)) or any(token in line for token in ("MODE_", "SHELL_SESSION_", "EXCEPTION", "BOOT_MODE", "GENOS_READY", "NORMAL_SHELL_READY", "frames_total="))):
                raise ValueError(f"unordered/forged mode proof: {line}; expected {expected}")
            return None
        self.reply += 1
        if self.reply == len(self.steps[self.step][1]):
            self.step += 1
            self.reply = 0
            if not self.complete:
                return self.steps[self.step][0]
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--timeout", type=int, default=90)
    options = parser.parse_args()
    if not 1 <= options.timeout <= 120:
        parser.error("timeout must be 1..120 seconds")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=source, timeout=30)
    evidence = source / "build/console-mode-evidence" / str(time.time_ns())
    evidence.mkdir(parents=True)
    manifest = {"status": "incomplete", "commit": commit, "source_clean": True,
        "archive_sha256": hashlib.sha256(archive).hexdigest(), "budget_seconds": options.timeout,
        "scope": "normal native modes; exact raw bytes/no echo; real shell exit/UD2/manager kill restoration"}
    try:
        manifest.update(environment(Path(firmware_path()), source))
        if not manifest["reference_environment_match"]:
            raise ValueError("reference environment mismatch")
        with tempfile.TemporaryDirectory(prefix="genos-console-mode-") as temporary:
            root = Path(temporary) / "source"
            root.mkdir()
            with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tree:
                tree.extractall(root, filter="data")
            patch = patch_fixture(root)
            (evidence / "fixture.patch").write_text(patch)
            manifest["fixture_sha256"] = hashlib.sha256(patch.encode()).hexdigest()
            with (evidence / "build.log").open("w") as output:
                subprocess.run(["cargo", "xtask", "build"], cwd=root, stdout=output,
                    stderr=subprocess.STDOUT, check=True, timeout=600)
            for name in ("genos.img", "image-mode.txt"):
                manifest[name + "_sha256"] = hashlib.sha256((root / "build" / name).read_bytes()).hexdigest()
            proof = ModeProof("MODE_" + str(time.time_ns()))
            manifest["result"] = boot(root, evidence, proof, options.timeout, decode_line=proof.decode_line)
            manifest["status"] = "passed"
    except BaseException as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        manifest["files_sha256"] = {str(path.relative_to(evidence)): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(evidence.rglob("*")) if path.is_file()}
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f'CONSOLE_MODE_{"OK" if manifest["status"] == "passed" else "FAILED"} evidence={evidence}', flush=True)


if __name__ == "__main__":
    main()
