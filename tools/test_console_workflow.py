#!/usr/bin/env python3
"""Qualify a bounded normal-console workflow over two cold QEMU boots.

This is host-stop/remount evidence, not guest shutdown, native pipelines or the
C5 eight-concurrent-application qualification. No guest source is patched.
"""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import select
import subprocess
import tempfile
import time

from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import firmware_path, require_clean_source
from test_scripting import disk_fixture

BANNER = "GenOS shell - type help to list commands."
HELP = "Use /USER/... for files; JOB is the number shown by run or ps."
QUOTAS = {
    "managed_processes_including_shell": ("kernel/src/userspace.rs", "MAX_ASYNC_PROCESSES", 4),
    "child_handles_per_process": ("crates/abi/src/lib.rs", "USER_PROCESS_HANDLE_CAPACITY", 3),
    "registry_entries_per_process": ("kernel/src/userspace.rs", "HANDLE_TABLE_CAPACITY", 20),
    "file_handles_per_process": ("crates/abi/src/lib.rs", "USER_FILE_HANDLE_CAPACITY", 4),
    "socket_handles_per_process": ("crates/abi/src/lib.rs", "USER_SOCKET_HANDLE_CAPACITY", 4),
    "stream_handles_per_process": ("crates/abi/src/lib.rs", "USER_STREAM_HANDLE_CAPACITY", 4),
    "streams": ("crates/abi/src/lib.rs", "USER_STREAM_CAPACITY", 8),
    "stream_bytes": ("crates/abi/src/lib.rs", "USER_STREAM_BUFFER_CAPACITY", 32),
    "heap_pages_per_process": ("crates/abi/src/lib.rs", "USER_HEAP_PAGE_CAPACITY", 32),
    "frames_per_owner_including_tables": ("kernel/src/frame_grant.rs", "USER_FRAME_LIMIT", 64),
    "global_frame_grants": ("kernel/src/frame_grant.rs", "GRANT_CAPACITY", 8192),
    "vfs_nodes": ("kernel/src/vfs.rs", "MAX_NODES", 32),
    "file_bytes": ("kernel/src/vfs.rs", "MAX_FILE_BYTES", 512),
    "path_bytes": ("kernel/src/vfs.rs", "MAX_PATH_BYTES", 64),
}


def quotas(root: Path) -> dict:
    result = {}
    for key, (file, name, expected) in QUOTAS.items():
        values = re.findall(r"\bconst " + name + r": \w+ = (\d+);", (root / file).read_text())
        if values != [str(expected)]:
            raise ValueError(f"quota changed: review workflow and documentation: {file}:{name}")
        result[key] = {"value": expected, "source": file, "constant": name}
    return result


def hex_lines(data: bytes) -> list[str]:
    return [f"{offset:08x}: " + " ".join(f"{byte:02x}" for byte in data[offset:offset + 16])
            for offset in range(0, len(data), 16)]


class WorkflowProof:
    def __init__(self, phase: str, nonce: str):
        if phase not in ("write", "remount") or re.fullmatch(r"WF_[0-9]+", nonce) is None:
            raise ValueError("invalid workflow phase/nonce")
        self.phase, self.nonce = phase, nonce
        self.data = (nonce + "\nsecond\n").encode()
        self.steps = [(None, ["BOOT_MODE normal", "@restore", "PERSISTENT_STORAGE_READY", "GENOS_READY", "NORMAL_SHELL_READY"])]
        self.step = self.reply = 0
        self.baseline = None
        self.jobs = set()
        self.generation = None
        self.awaiting_job = False

        def add(command, replies):
            if isinstance(command, str):
                command = (command + "\r").encode()
            self.steps.append((command, replies))
            # A unique command/result fence separates repeated replies and rejects
            # late/duplicated evidence from an earlier operation.
            fence = f"{nonce}_{len(self.steps)}"
            self.steps.append((("echo " + fence + "\r").encode(), [fence]))

        if phase == "write":
            add(b"echo " + nonce.encode() + b"_AX\x1b[D\x1b[3~B\r", [nonce + "_AB"])
            add(b"write /USER/CANCEL BAD\x03echo " + nonce.encode() + b"_CANCEL\r", [nonce + "_CANCEL"])
            add("cat /USER/CANCEL", ["file unavailable"])
            add("mem", ["@memory", "consistent=yes"])
            add("mkdir /USER/PROJECT", ["directory created"])
            add("cd /USER/PROJECT", ["/USER/PROJECT"])
            add("write NOTE draft", ["file written"])
            add("edit NOTE 1 " + nonce, ["file tool saved"])
            add("addline NOTE second", ["file tool saved"])
            add("edit NOTE 9 LOST", ["file tool failed; unchanged or storage quarantined"])
            add("cat NOTE", [nonce, "second"])
            # Eight distinct native processes, sequentially; no concurrency claim.
            for job in range(1, 9):
                add("wc NOTE", [f"@job:{job}", f"lines=2 words=2 bytes={len(self.data)}"])
                add("help", [HELP])  # scheduler turn before reap, as normal_boot
                add(f"wait {job}", [f"reaped job {job} exited status=0"])
            for job in range(9, 12):
                add("run init hold", [f"@job:{job}"])
            add("run init hold", ["job table full"])
            add("wait 9", ["job still running"])
            for job in range(9, 12):
                add(f"kill {job}", [f"killed job {job}"])
                add(f"wait {job}", [f"reaped job {job} killed status=137"])
            add("wait 9", ["job not found"])
            add("ps", ["no jobs"])
            add("mem", ["@memory", "consistent=yes"])
            add("run init hold", ["@job:12"])
            add("exit 1", ["SHELL_SESSION_RESTARTED", BANNER])
            add("pwd", ["/"])
            add("ps", ["no jobs"])
            add("mem", ["@memory", "consistent=yes"])
        else:
            add("cd /USER/PROJECT", ["/USER/PROJECT"])
        add("cat /USER/PROJECT/NOTE", [nonce, "second"])
        job = 1  # replacement shell (write phase) or fresh shell (remount phase)
        add("hex /USER/PROJECT/NOTE", [f"@job:{job}", *hex_lines(self.data)])
        add("help", [HELP])
        add("wait 1", ["reaped job 1 exited status=0"])
        add("ps", ["no jobs"])
        add("mem", ["@memory", "consistent=yes"])
        self.reserved = {line for _, replies in self.steps for line in replies if not line.startswith("@")}

    @property
    def complete(self):
        return self.step == len(self.steps)

    def observe(self, line: str) -> bytes | None:
        if any(token in line for token in ("EXCEPTION_FRAME", "EXCEPTION_FATAL", "KERNEL PANIC",
                "BOOTLOADER_PANIC", "RECOVERY_CONSOLE_READY", "_FAILED", "USER_CONSOLE_WRITE",
                "BOOT_MODE validation", "userspace lifecycle error")):
            raise ValueError("guest failure or wrong policy: " + line)
        replies = [] if self.complete else self.steps[self.step][1]
        expected = replies[self.reply] if self.reply < len(replies) else None
        matched = line == expected
        if expected == "@restore" and line.startswith("PERSISTENT_STORAGE_"):
            match = re.fullmatch(r"PERSISTENT_STORAGE_RESTORED generation=([1-9][0-9]*)", line)
            if match is None or (self.phase == "write" and match[1] != "1"):
                raise ValueError("missing/wrong recovered snapshot")
            self.generation = int(match[1])
            matched = True
        if expected == "@memory" and line.startswith("frames_total="):
            match = re.fullmatch(r"frames_total=(\d+) live=(\d+) free=(\d+)", line)
            if match is None:
                raise ValueError("malformed memory sample")
            sample = tuple(map(int, match.groups()))
            if sample[0] != sample[1] + sample[2] or self.baseline not in (None, sample):
                raise ValueError("frame leak/inconsistent accounting")
            self.baseline = sample
            matched = True
        # A spawned child can run before launch_job prints its announcement.
        # Require the identity exactly once and ordered stdout independently;
        # neither can complete this command without the other.
        native = not self.complete and self.steps[self.step][1][0].startswith("@job:")
        if native:
            replies = self.steps[self.step][1]
            if self.reply == 0:
                self.reply = 1
                self.awaiting_job = True
            expected = replies[self.reply] if self.reply < len(replies) else "@child-identity"
            matched = False
            if line.startswith("job "):
                job = replies[0].split(":")[1]
                match = re.fullmatch(r"job " + job + r" started task=([1-9][0-9]*) pid=([1-9][0-9]*)", line)
                if match is None or not self.awaiting_job or tuple(match.groups()) in self.jobs:
                    raise ValueError("wrong/duplicate child identity")
                self.jobs.add(tuple(match.groups()))
                self.awaiting_job = False
                matched = True
            elif self.reply < len(replies) and line == expected:
                self.reply += 1
                matched = True
        if not matched:
            if (line in self.reserved and not (self.step == 0 and line == BANNER)
                    or line.startswith(("WF_", "frames_total=", "job ", "reaped job ", "000000", "lines=", "PERSISTENT_STORAGE_", "SHELL_SESSION_", "BOOT_MODE ", "GENOS_READY", "NORMAL_SHELL_READY"))):
                raise ValueError(f"unordered workflow evidence: {line!r}; expected {expected!r}")
            return None
        if not native:
            self.reply += 1
        if self.reply == len(self.steps[self.step][1]) and not self.awaiting_job:
            self.step += 1
            self.reply = 0
            if not self.complete:
                return self.steps[self.step][0]
        return None


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def boot(root: Path, evidence: Path, disk: Path, proof: WorkflowProof, timeout: int) -> dict:
    profile = load_profile(root)
    args = qemu_args(root=root) + ["-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
        "-drive", profile["boot_drive"] + ",file=build/genos.img", "-device", profile["storage_controller"],
        "-drive", f"if=none,id=genos-data,format=raw,file={disk}", "-device", profile["storage_device"],
        "-net", "none", "-display", "none", "-monitor", "none", "-serial", "stdio", "-no-reboot"]
    (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
    started = time.monotonic()
    pending = bytearray()
    total = 0
    with (evidence / "serial.bin").open("wb") as serial, (evidence / "qemu.log").open("wb") as stderr:
        guest = subprocess.Popen(args, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr)
        try:
            completed = None
            while time.monotonic() - started < timeout:
                if guest.poll() is not None:
                    raise RuntimeError("QEMU exited before settled completion")
                ready, _, _ = select.select([guest.stdout], [], [], 0.05)
                if ready:
                    chunk = os.read(guest.stdout.fileno(), 4096)
                    if not chunk:
                        raise RuntimeError("serial ended before completion")
                    serial.write(chunk)
                    serial.flush()
                    total += len(chunk)
                    if total > 1024 * 1024:
                        raise ValueError("serial byte budget exceeded")
                    pending.extend(chunk)
                    while b"\n" in pending:
                        line, _, rest = pending.partition(b"\n")
                        pending[:] = rest
                        command = proof.observe(line.decode(errors="strict").rstrip("\r"))
                        if command:
                            guest.stdin.write(command)
                            guest.stdin.flush()
                    if proof.complete and completed is None:
                        completed = time.monotonic()
                if completed is not None and time.monotonic() - completed >= 0.5:
                    if bytes(pending) != b"genos> ":
                        raise ValueError("unexpected trailing serial bytes")
                    return {"steps": len(proof.steps), "frame_baseline": proof.baseline,
                        "native_and_init_processes": len(proof.jobs), "generation": proof.generation,
                        "elapsed_ms": round((time.monotonic() - started) * 1000)}
            raise TimeoutError(f"workflow deadline: step={proof.step} reply={proof.reply}")
        finally:
            guest.terminate()
            try:
                guest.wait(timeout=5)
            except subprocess.TimeoutExpired:
                guest.kill()
                guest.wait(timeout=5)
            finally:
                guest.stdin.close()
                guest.stdout.close()


def campaign(root: Path, evidence: Path, timeout: int) -> dict:
    # No writable VM disk or extracted source is left in the repository.
    with tempfile.TemporaryDirectory(prefix="genos-console-workflow-") as temporary:
        disk = Path(temporary) / "data.img"
        disk.write_bytes(disk_fixture({"SEED": b"seed"}))
        nonce = "WF_" + str(time.time_ns())
        result = {"nonce": nonce, "expected_file_hex": (nonce + "\nsecond\n").encode().hex(),
            "initial_disk_sha256": digest(disk), "phases": {}}
        for phase in ("write", "remount"):
            output = evidence / phase
            output.mkdir()
            proof = WorkflowProof(phase, nonce)
            result["phases"][phase] = {"status": "incomplete"}
            (evidence / "progress.json").write_text(json.dumps(result, indent=2) + "\n")
            try:
                result["phases"][phase] = boot(root, output, disk, proof, timeout) | {"status": "passed"}
                result[phase + "_disk_sha256"] = digest(disk)
            except Exception as error:
                result["phases"][phase] = {"status": "failed", "failure": str(error),
                    "step": proof.step, "reply": proof.reply}
                raise
            finally:
                (evidence / "progress.json").write_text(json.dumps(result, indent=2) + "\n")
        if result["phases"]["remount"]["generation"] <= 1:
            raise ValueError("fresh boot did not recover a new snapshot")
        if result["write_disk_sha256"] != result["remount_disk_sha256"]:
            raise ValueError("read-only workflow unexpectedly mutated disk on remount")
        return result


def main():
    root = Path(__file__).resolve().parents[1]
    commit = require_clean_source(root)
    evidence = root / "build/console-workflow-evidence" / str(time.time_ns())
    evidence.mkdir(parents=True)
    record = {"status": "incomplete", "commit": commit, "source_clean": True,
        "scope": "bounded workflow; host stop and fresh boot; no native pipeline or eight-live-app proof",
        "budget_seconds_per_boot": 120}
    try:
        record["quotas_compile_time"] = quotas(root)
        record["environment"] = environment(firmware_path(), root)
        if not record["environment"]["reference_environment_match"] or load_profile(root)["memory"] != "512M":
            raise ValueError("512 MiB reference environment mismatch")
        with (evidence / "build.log").open("w") as log:
            subprocess.run(["cargo", "xtask", "build-release"], cwd=root, stdout=log,
                stderr=subprocess.STDOUT, check=True, timeout=600)
        record["image_sha256"] = digest(root / "build/genos.img")
        record["result"] = campaign(root, evidence, 120)
        if require_clean_source(root) != commit:
            raise ValueError("source changed during workflow")
        record["status"] = "passed"
    except Exception as error:
        record.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        record["files_sha256"] = {str(p.relative_to(evidence)): digest(p)
            for p in evidence.rglob("*") if p.is_file()}
        (evidence / "manifest.json").write_text(json.dumps(record, indent=2) + "\n")
        print(f"CONSOLE_WORKFLOW status={record['status']} evidence={evidence}", flush=True)


if __name__ == "__main__":
    main()
