#!/usr/bin/env python3
"""Prove real shell CPU faults and failed replacement allocation reach usable recovery.

Disposable normal-image fixtures change only the fault instruction or enable the
existing allocator failure seam at replacement. Trap, cleanup, restart budget,
serial recovery and storage discovery remain production implementations.
"""
from __future__ import annotations

import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
from queue import Empty, Queue
import re
import subprocess
import tarfile
import tempfile
import threading
import time

from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import FRAME, firmware_path, replace_once, require_clean_source

CASES = ("cpu-fault", "allocation-failure")
BANNER = "GenOS shell - type help to list commands."
BOOT_EXCEPTIONS = (
    "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
    "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated",
)
CFG = '#[cfg(feature = "memory-test-faults")]\n'


def patch_fixture(root: Path, case: str) -> str:
    if case not in CASES:
        raise ValueError("unknown session fixture")
    names = ["userspace/shell/src/main.rs"] if case == "cpu-fault" else [
        "kernel/src/memory.rs", "kernel/src/userspace.rs"]
    before = {name: (root / name).read_text() for name in names}
    after = dict(before)
    if any("session-fault" in text or "SESSION_ALLOCATION_FAILURE_ARMED" in text for text in before.values()):
        raise ValueError("session fixture already installed")
    if case == "cpu-fault":
        name = names[0]
        anchor = "    let line = &command[..len];\n"
        after[name] = replace_once(before[name], anchor, anchor + '''    if line == b"session-fault" {
        // Fixture-only real Ring 3 invalid-opcode instruction.
        unsafe { core::arch::asm!("ud2", options(noreturn)); }
    }
''')
    else:
        # Only the existing allocation seam is enabled. Later validation-only
        # stress functions retain their feature gates; normal boot stays normal.
        name = names[0]
        if before[name].count(CFG) != 7:
            raise ValueError("allocator fault fixture gates changed")
        after[name] = before[name].replace(CFG, "", 4)
        name = names[1]
        anchor = "        self.spawn_shell(task_id).map(|pid| (pid, terminal))"
        after[name] = replace_once(before[name], anchor,
            '        crate::serial::println("SESSION_ALLOCATION_FAILURE_ARMED cutoff=0");\n'
            '        crate::memory::fail_after(Some(0));\n' + anchor)
    for name in names:
        (root / name).write_text(after[name])
    return "".join("".join(difflib.unified_diff(before[name].splitlines(True),
        after[name].splitlines(True), fromfile="a/" + name, tofile="b/" + name)) for name in names)


class SessionProof:
    def __init__(self, case: str, nonce: str):
        if case not in CASES or re.fullmatch(r"[A-Za-z0-9_]+", nonce) is None:
            raise ValueError("invalid session proof case or nonce")
        self.case = case
        self.steps: list[tuple[str | None, list[str]]] = [
            (None, ["BOOT_MODE normal", *BOOT_EXCEPTIONS, "PERSISTENT_STORAGE_UNAVAILABLE", "GENOS_READY", "NORMAL_SHELL_READY"])]
        if case == "cpu-fault":
            self.steps += [
                ("mem", ["genos> mem", "@memory", "consistent=yes"]),
                ("session-fault", ["genos> session-fault", "@fault", "SHELL_SESSION_RESTARTED", BANNER]),
                ("echo " + nonce, ["genos> echo " + nonce, nonce]),
                ("mem", ["genos> mem", "@memory", "consistent=yes"]),
            ]
            for _ in range(2):
                self.steps.append(("session-fault", ["genos> session-fault", "@fault", "SHELL_SESSION_RESTARTED", BANNER]))
            self.steps.append(("session-fault", ["genos> session-fault", "@fault", "SHELL_SESSION_RESTART_EXHAUSTED limit=3", "RECOVERY_CONSOLE_READY"]))
        else:
            self.steps.append(("exit 1", ["genos> exit 1", "SESSION_ALLOCATION_FAILURE_ARMED cutoff=0",
                "SHELL_SESSION_RESTART_FAILED policy=stop", "userspace lifecycle error", "RECOVERY_CONSOLE_READY"]))
        self.steps += [
            ("mount readonly", ["recovery> mount readonly", "recovery mount unavailable; prior view retained"]),
            ("status", ["recovery> status", "recovery view=mounted-ram access=readonly", "state=error"]),
            ("cat /TMP/SESSION.TXT", ["recovery> cat /TMP/SESSION.TXT", "session-only RAM data", "recovery read complete"]),
            ("export /TMP/SESSION.TXT", ["recovery> export /TMP/SESSION.TXT", "RECOVERY_EXPORT_BEGIN bytes=21",
                "hex=73657373696f6e2d6f6e6c792052414d2064617461", "RECOVERY_EXPORT_END"]),
            ("cat /" + nonce, ["recovery> cat /" + nonce, "recovery file unavailable"]),
            ("help", ["recovery> help", "recovery: help status ls cat /PATH export /PATH",
                "mount readonly: recover media snapshot; no writes or durability acknowledgement"]),
        ]
        self.reserved = {line for _, replies in self.steps for line in replies if not line.startswith("@")}
        self.step = 0
        self.reply = 0
        self.baseline: tuple[int, int, int] | None = None
        self.faults = 0

    @property
    def complete(self) -> bool:
        return self.step == len(self.steps)

    def observe(self, line: str) -> bytes | None:
        if any(marker in line for marker in ("KERNEL PANIC", "BOOTLOADER_PANIC", "EXCEPTION_FATAL_HALT", "EXCEPTION_TERMINAL", "BOOT_MODE validation")):
            raise ValueError("unexpected terminal fault or validation boot")
        if self.complete:
            if "EXCEPTION" in line or "_FAILED" in line or "SHELL_SESSION_" in line:
                raise ValueError("failure after completion")
            return None
        expected = self.steps[self.step][1][self.reply]
        matched = line == expected
        if expected == "@fault" and line.startswith("EXCEPTION_FRAME"):
            frame = FRAME.fullmatch(line)
            if frame is None:
                raise ValueError("malformed shell exception frame")
            fields = [int(field, 10 if index < 2 else 16) for index, field in enumerate(frame.groups())]
            vector, cpl, error, rip, cs, _, rsp, ss, _ = fields
            if (vector, cpl, error, cs, ss) != (6, 3, 0, 0x33, 0x2b):
                raise ValueError("fault is not Ring 3 UD2")
            if not 0x400000001000 <= rip < 0x400000009000 or not 0x40000000c000 <= rsp <= 0x400000010000:
                raise ValueError("shell fault outside executable or stack range")
            self.faults += 1
            matched = True
        if expected == "@memory" and line.startswith("frames_total="):
            values = re.fullmatch(r"frames_total=(\d+) live=(\d+) free=(\d+)", line)
            if values is None:
                raise ValueError("malformed frame accounting")
            current = tuple(map(int, values.groups()))
            if current[0] != current[1] + current[2]:
                raise ValueError("inconsistent frame accounting")
            if self.baseline is not None and current != self.baseline:
                raise ValueError("replacement leaked physical frames")
            self.baseline = current
            matched = True
        if not matched:
            significant = ("EXCEPTION", "SHELL_SESSION_", "SESSION_ALLOCATION_", "RECOVERY_CONSOLE_READY",
                "BOOT_MODE", "NORMAL_SHELL_READY", "GENOS_READY", "_FAILED", "userspace lifecycle error")
            if (any(marker in line for marker in significant)
                    or line in self.reserved and not (line == BANNER and self.step == 0)
                    or line.startswith("frames_total=")):
                raise ValueError(f"unexpected, duplicated or unordered proof: {line}")
            return None
        self.reply += 1
        if self.reply == len(self.steps[self.step][1]):
            self.step += 1
            self.reply = 0
            if not self.complete:
                return (self.steps[self.step][0] + "\r").encode()
        return None


def boot(root: Path, evidence: Path, proof: SessionProof, timeout: int, decode_line=None) -> dict:
    profile = load_profile(root)
    firmware = firmware_path()
    args = qemu_args(root=root) + ["-drive", f"if=pflash,format=raw,readonly=on,file={firmware}",
        "-drive", profile["boot_drive"] + ",file=build/genos.img", "-net", "none",
        "-display", "none", "-monitor", "none", "-serial", "stdio", "-no-reboot"]
    (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
    output: Queue[str | Exception | None] = Queue()
    started = time.monotonic()
    with (evidence / "serial.log").open("w") as serial, (evidence / "qemu.log").open("wb") as stderr:
        guest = subprocess.Popen(args, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr)
        assert guest.stdout is not None and guest.stdin is not None

        def read_serial() -> None:
            try:
                for raw in guest.stdout:
                    line = decode_line(raw) if decode_line else raw.decode(errors="replace").rstrip("\r\n")
                    serial.write(line + "\n")
                    serial.flush()
                    output.put(line)
            except Exception as error:
                output.put(error)
            finally:
                output.put(None)

        reader = threading.Thread(target=read_serial, daemon=True)
        reader.start()
        try:
            completed_at = None
            while time.monotonic() - started < timeout:
                if guest.poll() is not None:
                    raise RuntimeError("guest exited before ordered proof settled")
                try:
                    line = output.get(timeout=0.1)
                except Empty:
                    if completed_at is not None and time.monotonic() - completed_at >= 0.5:
                        return {"command": args, "faults": proof.faults,
                            "frame_baseline": proof.baseline, "completed_ms": round((time.monotonic() - started) * 1000)}
                    continue
                if isinstance(line, Exception):
                    raise RuntimeError("serial reader failed") from line
                if line is None:
                    raise RuntimeError("serial ended before ordered proof settled")
                command = proof.observe(line)
                if command:
                    guest.stdin.write(command)
                    guest.stdin.flush()
                if proof.complete and completed_at is None:
                    completed_at = time.monotonic()
            raise TimeoutError("session recovery exceeded deadline")
        finally:
            guest.terminate()
            try:
                guest.wait(timeout=5)
            except subprocess.TimeoutExpired:
                guest.kill()
                guest.wait(timeout=5)
            reader.join(timeout=5)
            if reader.is_alive():
                raise RuntimeError("serial reader failed to stop")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--timeout", type=int, default=60)
    options = parser.parse_args()
    if not 1 <= options.timeout <= 120:
        parser.error("timeout must be 1..120 seconds")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=source, timeout=30)
    campaign = source / "build/session-recovery-evidence" / str(time.time_ns())
    failures = []
    for case in (options.case,) if options.case else CASES:
        evidence = campaign / case
        evidence.mkdir(parents=True)
        manifest = {"status": "incomplete", "case": case, "commit": commit, "source_clean": True,
            "archive_sha256": hashlib.sha256(archive).hexdigest(), "budget_seconds": options.timeout,
            "scope": "normal boot; absent storage/NIC; real shell fault or failed replacement allocation"}
        try:
            manifest.update(environment(Path(firmware_path()), source))
            if not manifest["reference_environment_match"]:
                raise ValueError("reference environment mismatch")
            with tempfile.TemporaryDirectory(prefix="genos-session-recovery-") as temporary:
                root = Path(temporary) / "source"
                root.mkdir()
                with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tree:
                    tree.extractall(root, filter="data")
                patch = patch_fixture(root, case)
                (evidence / "fixture.patch").write_text(patch)
                manifest["fixture_sha256"] = hashlib.sha256(patch.encode()).hexdigest()
                with (evidence / "build.log").open("w") as output:
                    subprocess.run(["cargo", "xtask", "build"], cwd=root, stdout=output,
                        stderr=subprocess.STDOUT, check=True, timeout=600)
                for name in ("genos.img", "image-mode.txt"):
                    manifest[name + "_sha256"] = hashlib.sha256((root / "build" / name).read_bytes()).hexdigest()
                manifest["result"] = boot(root, evidence, SessionProof(case, "SESSION_" + str(time.time_ns())), options.timeout)
                manifest["status"] = "passed"
        except BaseException as error:
            manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
            failures.append(case)
            if isinstance(error, (KeyboardInterrupt, SystemExit)):
                raise
        finally:
            manifest["files_sha256"] = {str(path.relative_to(evidence)): hashlib.sha256(path.read_bytes()).hexdigest()
                for path in sorted(evidence.rglob("*")) if path.is_file()}
            (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f'SESSION_RECOVERY_{"OK" if manifest["status"] == "passed" else "FAILED"} case={case} evidence={evidence}', flush=True)
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
