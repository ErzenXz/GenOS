#!/usr/bin/env python3
"""Exercise real shell pipelines and exact redirected bytes on the reference VM."""
from __future__ import annotations
import argparse
import hashlib
import json
import re
from pathlib import Path
from queue import Empty, Queue
import struct
import subprocess
import threading
import time

from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import firmware_path, require_clean_source
from test_scripting import BANNER, VALIDATION_BANNER, disk_fixture, elf_layout

SERIAL_BYTE_BUDGET = 1024 * 1024

DATA = (b"abcdefghijklmnopqrstuvwxyzABCDEF" * 16)
FIXTURES = {"IN": DATA, "HALF": DATA[:256], "OUT": b"obsolete suffix", "APP": b"obsolete" * 64, "FULL": b"x" * ((1 << 20) - 512)}
EXPECTED = {"OUT": DATA, "APP": DATA, "EARLY": DATA[:3], "FULL": FIXTURES["FULL"] + bytes(97 + i % 26 for i in range(512))}


def snapshot_files(image: bytes) -> tuple[int, dict[str, bytes]]:
    """Independently verify checksums and decode the newest committed GFS2 slot."""
    valid = []
    for sector in (65, 105):
        slot = bytearray(image[sector * 512:(sector + 40) * 512])
        if len(slot) != 40 * 512 or slot[:4] != b"GFS2":
            continue
        version, count, committed, generation = struct.unpack_from("<HBBQ", slot, 4)
        used, expected = struct.unpack_from("<II", slot, 16)
        if version not in (3, 4) or committed != 0xa5 or not 1 <= count <= 30 or not 64 <= used <= len(slot):
            continue
        slot[20:24] = bytes(4)
        checksum = 0x811c9dc5
        for byte in slot:
            checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
        if checksum != expected:
            continue
        cursor, files, payload = 64, {}, 0
        base = (145 + (sector - 65) // 40 * 4096) * 512
        if version == 4 and (used > 3072 or base + (2 << 20) > len(image)):
            continue
        for index in range(count):
            if cursor + 4 > used:
                raise ValueError("truncated snapshot entry")
            size, kind, length = struct.unpack_from("<BBH", slot, cursor)
            cursor += 4
            actual = struct.unpack_from("<I", slot, 3072 + 4 * index)[0] if version == 4 else length
            if (not 1 <= size <= 64 or kind not in (1, 2)
                    or (version == 4 and (length or actual > 1 << 20 or payload + actual > 2 << 20))
                    or (version == 3 and (length > 8192 or payload + length > 17 * 1024))
                    or (kind == 2 and actual) or cursor + size + length > used):
                raise ValueError("invalid snapshot entry")
            name = bytes(slot[cursor:cursor + size]).decode("ascii")
            cursor += size
            if not name.startswith("/USER/") or name in files:
                raise ValueError("invalid snapshot path")
            files[name] = (bytes(image[base + payload:base + payload + actual]) if version == 4
                           else bytes(slot[cursor:cursor + length]))
            payload += actual
            cursor += length
        if cursor != used:
            raise ValueError("snapshot trailing entries")
        if version == 4:
            for start in range(0, payload, 4096):
                digest = 0x811c9dc5
                for byte in image[base + start:base + min(start + 4096, payload)]:
                    digest = ((digest ^ byte) * 0x01000193) & 0xffffffff
                if struct.unpack_from("<I", slot, 4096 + 4 * (start // 4096))[0] != digest:
                    break
            else:
                valid.append((generation, files))
        else:
            valid.append((generation, files))
    if not valid:
        raise ValueError("no valid committed snapshot")
    return max(valid, key=lambda candidate: candidate[0])


class Proof:
    # `jobs` is a second boot of the normal image. Background job control and
    # the foreground scenarios each get the whole unchanged per-boot deadline.
    MODES = ("normal", "jobs", "validation")

    def __init__(self, mode: str, nonce: str):
        if mode not in self.MODES or re.fullmatch(r"PIPE_[A-Za-z0-9]+", nonce) is None:
            raise ValueError("invalid mode/nonce")
        self.mode = "validation" if mode == "validation" else "normal"
        self.steps = [(None, [f"BOOT_MODE {self.mode}", "PERSISTENT_STORAGE_RESTORED generation=1",
            "@shell" if mode == "validation" else "GENOS_READY",
            VALIDATION_BANNER if mode == "validation" else BANNER])]
        if mode == "validation":
            self.steps[0][1].append("GENOS_READY")
        def add(command, replies):
            self.steps.append(((command + "\r").encode() if isinstance(command, str) else command, replies))
            fence = f"{nonce}_{len(self.steps)}"
            self.steps.append((("echo " + fence + "\r").encode(), [fence]))
        def scenario(command, replies):
            add(command, replies)
            add("ps", ["no jobs"])
            add("mem", ["@memory", "consistent=yes"])
        add("mem", ["@memory", "consistent=yes"])
        if mode != "jobs":
            scenario("cat < /USER/IN | slow | cat > /USER/OUT", ["pipeline stages=0,0,0", "pipeline status=0"])
            scenario("cat < /USER/HALF > /USER/APP", ["pipeline stages=0", "pipeline status=0"])
            scenario("cat < /USER/HALF >> /USER/APP", ["pipeline stages=0", "pipeline status=0"])
            scenario("gen | cat | take > /USER/EARLY", ["pipeline stages=141,141,0", "pipeline status=0"])
            scenario("gen | die | cat", ["pipeline peer parked", "pipeline stages=141,7,0", "pipeline status=0"])
            scenario("gen | cat | die", ["pipeline stages=141,141,7", "pipeline status=7"])
            scenario("gen | fault | cat", ["pipeline peer parked", "@fault", "pipeline stages=141,134,0", "pipeline status=0"])
            # Do not fence between observing the parked state and sending Ctrl-C:
            # the shell still owns a foreground command and cannot accept a fence.
            self.steps.append((b"gen | cat | hold\r", ["pipeline parked"]))
            scenario(b"\x03", ["pipeline canceled waits=2", "@canceled-stages", "pipeline status=130"])
            # Real work has reached the console; no hold worker, parked marker or
            # wait_input call participates. Interrupt while slow is still running.
            # Repeat to catch a pending cancellation leaking into the next command.
            for _ in range(2):
                self.steps.append((b"gen | slow | cat\r", ["@running-bytes"]))
                # A lone Escape expires as an editor Cancel at the prompt. While
                # armed it must leave the pipeline alive through the next chunk.
                self.steps.append((b"\x1b", ["@running-bytes-second"]))
                scenario(b"\x03", ["@running-canceled-waits", "@running-canceled-stages", "pipeline status=130"])
            for position, command in enumerate(("missing | cat | cat", "gen | missing | cat", "gen | cat | missing"), 1):
                scenario(command, [f"pipeline setup failed stage={position}", "pipeline status=125"])
            scenario("gen | cat | cat >> /USER/FULL", ["@overflow-stages", "pipeline status=2"])
            scenario("cat < /USER > /USER/DIRECTORY", ["@aborted-single-stages", "pipeline status=2"])
            for command, status in (("cat < /USER/IN > /MEMORY.STATUS", 2),
                                    ("cat < /USER/ABSENT > /USER/NOFILE", 2),
                                    ("gen | cat | cat | cat", 125),
                                    ("gen || cat", 125)):
                scenario(command, [f"pipeline status={status}"])
        if mode == "normal":
            # Each key stage waits for actual foreground authority. The two
            # stages contend for the same mode and receive one raw byte each.
            self.steps.append((b"pipe | pipe\r", ["pipeline key ready"]))
            self.steps.append((b"\x1b", ["pipeline key ready"]))
            scenario(b"\x1b", ["pipeline stages=27,27", "pipeline status=27"])
            self.steps.append((b"pipe | cat\r", ["pipeline key ready"]))
            scenario(b"!", ["@fault", "pipeline stages=134,0", "pipeline status=0"])
        if mode == "jobs":
            add("touch /TMP/A", ["file touched"])
            add("touch /TMP/B", ["file touched"])
            add("bg pipe > /TMP/A", ["started pipeline 1"])
            add("bg hold > /TMP/B", ["started pipeline 2"])
            add("bg hold > /TMP/B", ["pipeline slot full; use jobs then fg or cancel"])
            add("pause %1", ["paused pipeline 1"])
            add("waitfor %1 2", ["pending pipeline 1"])
            add("jobs", ["paused pipeline 1", "running pipeline 2"])
            self.steps.append((b"fg 1\r", ["pipeline key ready"]))
            add(b"\x03", ["pipeline canceled waits=0", "pipeline stages=137", "pipeline status=130"])
            add("cancel 1", ["unknown pipeline; use jobs"])
            add("jobs", ["running pipeline 2"])
            # A live background drain must fit alongside all three stages.
            self.steps.append((b"gen | cat | hold\r", ["pipeline parked"]))
            add(b"\x03", ["pipeline canceled waits=2", "@canceled-stages", "pipeline status=130"])
            add("pause %2", ["paused pipeline 2"])
            add("resume %2", ["resumed pipeline 2"])
            add("stop %2", ["pipeline canceled waits=0", "pipeline stages=137", "pipeline status=130"])
            add("bg gen | slow > /TMP/A", ["started pipeline 3"])
            add("waitfor %3 0", ["pending pipeline 3"])
            add("bg gen | cat | hold > /TMP/B", ["started pipeline 4"])
            add("cancel 4", ["@running-canceled-waits", "@running-canceled-stages", "pipeline status=130"])
            add("fg 3", ["pipeline stages=0,0", "pipeline status=0"])
            add("bg gen > /TMP/A", ["started pipeline 5"])
            add("waitfor %5 1000", ["pipeline stages=0", "pipeline status=0"])
            add("cancel 5", ["unknown pipeline; use jobs"])
            add("bg hold > /TMP/B", ["started pipeline 6"])
            add("pause all", ["paused pipeline 6"])
            add("write /TMP/C.SH 'echo live-script'", ["file written"])
            add("source /TMP/C.SH", ["live-script", "script status=0"])
            add("jobs", ["paused pipeline 6"])
            add("stop all", ["pipeline canceled waits=0", "pipeline stages=137", "pipeline status=130"])
            scenario("jobs", ["no pipelines"])
        self.shell_pid = None
        self.guest_ready = False
        self.spawn_ready = False
        self.interrupt_ready = False
        self.step = self.reply = 0
        self.baseline = None
        self.reserved = {line for _, replies in self.steps for line in replies}
        self.reserved.add("".join(chr(97 + i % 26) for i in range(80)))
        self.reserved.add("".join(chr(97 + i % 26) for i in range(80, 160)))

    @property
    def complete(self):
        return self.step == len(self.steps)

    def observe(self, line: str) -> bytes | None:
        if line == "CONSOLE_INTERRUPT_READY authenticated=true coalesced=true lifecycle=true reclaimed=true":
            if self.mode != "validation" or self.interrupt_ready or self.spawn_ready or self.shell_pid is not None:
                raise ValueError("duplicate/wrong-policy interrupt readiness")
            self.interrupt_ready = True
            return None
        if line == "PIPELINE_SPAWN_READY atomic=true denied=true startup=true reclaimed=true":
            if self.mode != "validation" or self.spawn_ready or self.shell_pid is not None or not self.interrupt_ready:
                raise ValueError("duplicate/wrong-policy spawn readiness")
            self.spawn_ready = True
            return None
        if line.startswith("EXCEPTION_FRAME") and self.mode == "validation" and self.shell_pid is None:
            return None
        traced = False
        if self.mode == "validation" and not self.guest_ready and self.shell_pid is not None and line.startswith("USER_CONSOLE_WRITE"):
            match = re.fullmatch(r"USER_CONSOLE_WRITE pid=(\d+) text=(.*)", line)
            if match is None or int(match[1]) != self.shell_pid:
                raise ValueError("malformed/wrong-owner startup output")
            line, traced = match[2], True
        if not self.complete and self.steps[self.step][1][self.reply] == "@fault" and line.startswith("EXCEPTION_FRAME"):
            if re.fullmatch(r"EXCEPTION_FRAME vector=6 cpl=3 error=0x0 rip=0x[0-9a-f]+ cs=0x[0-9a-f]+ rflags=0x[0-9a-f]+ rsp=0x[0-9a-f]+ ss=0x[0-9a-f]+ cr2=0x[0-9a-f]+", line) is None:
                raise ValueError("wrong/malformed pipeline fault")
            line = "@fault"
        if any(token in line for token in ("USER_SHELL_INVALID", "EXCEPTION_FRAME", "EXCEPTION_FATAL", "KERNEL PANIC", "BOOTLOADER_PANIC", "RECOVERY_CONSOLE_READY", "userspace lifecycle error", "_FAILED")):
            raise ValueError("guest failed: " + line)
        if line.startswith("BOOT_MODE ") and line != f"BOOT_MODE {self.mode}":
            raise ValueError("wrong boot policy")
        expected = None if self.complete else self.steps[self.step][1][self.reply]
        matched = line == expected
        if expected == "@running-bytes" and line == "".join(chr(97 + i % 26) for i in range(80)):
            matched = True
        if expected == "@running-bytes-second" and line == "".join(chr(97 + i % 26) for i in range(80, 160)):
            matched = True
        if expected == "@running-canceled-waits" and line.startswith("pipeline canceled waits="):
            if re.fullmatch(r"pipeline canceled waits=[0-3]", line) is None:
                raise ValueError("invalid running cancellation wait count")
            matched = True
        if matched and self.mode == "validation" and self.step == 0 and self.shell_pid is not None and expected != "GENOS_READY" and not traced:
            raise ValueError("startup output lacks authenticated trace")
        if expected in ("@overflow-stages", "@aborted-single-stages") and line.startswith("pipeline stages="):
            pattern = r"pipeline stages=(0|137|141),(0|137|141),(0|137|141)" if expected == "@overflow-stages" else r"pipeline stages=(0|137|141)"
            if re.fullmatch(pattern, line) is None:
                raise ValueError("invalid aborted stage statuses")
            matched = True
        if expected == "@canceled-stages" and line.startswith("pipeline stages="):
            if re.fullmatch(r"pipeline stages=(130|137),(130|137),(130|137)", line) is None:
                raise ValueError("invalid cancellation stage statuses")
            matched = True
        if expected == "@running-canceled-stages" and line.startswith("pipeline stages="):
            # A runnable stream worker may observe broken peer (141) when
            # boundary handles close before its controlled kill is dispatched.
            # Require an actual killed member and forbid successful completion.
            if re.fullmatch(r"pipeline stages=(130|137|141),(130|137|141),(130|137|141)", line) is None or "137" not in line:
                raise ValueError("invalid running cancellation stage statuses")
            matched = True
        if expected == "@shell":
            match = re.fullmatch(r"USER_SHELL_SPAWN pid=([1-9][0-9]*) task=256 supervisor=0x[0-9a-f]+", line)
            if match:
                if not self.spawn_ready:
                    raise ValueError("native pipeline spawn probe missing")
                self.shell_pid, matched = int(match[1]), True
        if expected == "@memory" and line.startswith("frames_total="):
            match = re.fullmatch(r"frames_total=(\d+) live=(\d+) free=(\d+)", line)
            if match is None:
                raise ValueError("malformed memory sample")
            sample = tuple(map(int, match.groups()))
            if sample[0] != sample[1] + sample[2] or self.baseline not in (None, sample):
                raise ValueError("frame leak/inconsistent accounting")
            self.baseline, matched = sample, True
        if not matched:
            if line in self.reserved or line.startswith(("PIPE_", "pipeline ", "frames_total=")):
                raise ValueError(f"unordered pipeline evidence: {line}; expected {expected}")
            return None
        if line == "GENOS_READY":
            self.guest_ready = True
        self.reply += 1
        if self.reply == len(self.steps[self.step][1]):
            self.step += 1
            self.reply = 0
            if not self.complete:
                return self.steps[self.step][0]
        return None


def drive_proof(process, queue: Queue, proof: Proof, started: float, timeout: int) -> None:
    """Require timely proof, then observe a full bounded trailing-failure window."""
    proof_deadline = started + timeout
    completed = None
    total = 0
    while True:
        now = time.monotonic()
        deadline = proof_deadline if completed is None else completed + 0.5
        if completed is None and now >= deadline:
            raise TimeoutError(f"pipeline proof deadline step={proof.step} reply={proof.reply}")
        if process.poll() is not None:
            raise RuntimeError("QEMU exited before completion")
        try:
            # Drain already queued output before accepting the trailing guard.
            line = queue.get(timeout=max(0.0, min(0.1, deadline - now)))
        except Empty:
            if completed is not None and time.monotonic() >= deadline:
                return
            continue
        observed = time.monotonic()
        # Queue waits must never admit a proof after its original deadline.
        if completed is None and observed >= proof_deadline:
            raise TimeoutError(f"pipeline proof deadline step={proof.step} reply={proof.reply}")
        if line is None:
            raise RuntimeError("serial ended before completion")
        total += len(line) + 1  # Include the serial newline, even for empty lines.
        if total > SERIAL_BYTE_BUDGET:
            raise ValueError("serial byte budget exceeded")
        command = proof.observe(line)
        if command:
            process.stdin.write(command)
            process.stdin.flush()
        if proof.complete and completed is None:
            completed = observed


def boot(root: Path, evidence: Path, mode: str, timeout: int) -> dict:
    nonce = "PIPE_" + str(time.time_ns())
    files = FIXTURES
    image = disk_fixture(files)
    disk = evidence / "data.img"
    try:
        disk.write_bytes(image)
        profile = load_profile(root)
        args = qemu_args(root=root) + ["-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
            "-drive", profile["boot_drive"] + ",file=build/genos.img", "-device", profile["storage_controller"],
            "-drive", f"if=none,id=genos-data,format=raw,file={disk}", "-device", profile["storage_device"],
            "-net", "none", "-display", "none", "-monitor", "none", "-serial", "stdio", "-no-reboot"]
        (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
        (evidence / "fixtures.json").write_text(json.dumps({name: None if data is None else data.decode() for name, data in files.items()}, indent=2) + "\n")
        proof = Proof(mode, nonce)
        queue = Queue()
        started = time.monotonic()
        with (evidence / "serial.log").open("w") as serial, (evidence / "qemu.log").open("wb") as stderr:
            process = subprocess.Popen(args, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr)
            def reader():
                for raw in iter(lambda: process.stdout.readline(4098), b""):
                    line = raw.decode(errors="replace").rstrip("\r\n")
                    if len(line) > 4096:
                        queue.put("PIPE_SERIAL_LINE_BUDGET_EXCEEDED")
                        return
                    serial.write(line + "\n")
                    serial.flush()
                    queue.put(line)
                queue.put(None)
            thread = threading.Thread(target=reader, daemon=True)
            thread.start()
            try:
                drive_proof(process, queue, proof, started, timeout)
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
                process.stdin.close()
                process.stdout.close()
                thread.join(timeout=5)
                if thread.is_alive():
                    raise RuntimeError("serial reader did not stop")
        generation, actual = snapshot_files(disk.read_bytes())
        (evidence / "decoded-files.json").write_text(json.dumps({name: {
            "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(), "hex": data.hex()
        } for name, data in actual.items()}, indent=2) + "\n")
        if "/USER/NOFILE" in actual:
            raise ValueError("missing input created an output before admission")
        for name in ("IN", "HALF"):
            if actual.get("/USER/" + name) != FIXTURES[name]:
                raise ValueError("pipeline mutated source fixture: " + name)
        expected_files = FIXTURES if mode == "jobs" else EXPECTED
        for name, expected in expected_files.items():
            if actual.get("/USER/" + name) != expected:
                raise ValueError("redirected bytes differ: " + name)
        if mode != "jobs" and generation <= 1:
            raise ValueError("redirects did not commit a new snapshot")
        result = {"frame_baseline": proof.baseline, "steps": len(proof.steps), "nonce": nonce,
            "fixture_sha256": hashlib.sha256(image).hexdigest(), "generation": generation,
            "outputs": {name: {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()} for name, data in ((name, actual["/USER/" + name]) for name in expected_files)}}
        (evidence / "outputs.json").write_text(json.dumps(result, indent=2) + "\n")
        return result
    finally:
        disk.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=Proof.MODES)
    parser.add_argument("--timeout", type=int, default=90)
    options = parser.parse_args()
    if not 1 <= options.timeout <= 120:
        parser.error("timeout must be 1..120 seconds")
    root = Path(__file__).resolve().parents[1]
    commit = require_clean_source(root)
    campaign = root / "build/pipeline-evidence" / str(time.time_ns())
    campaign.mkdir(parents=True)
    metadata = environment(Path(firmware_path()), root)
    if not metadata["reference_environment_match"]:
        raise ValueError("reference environment mismatch")
    for mode in (options.mode,) if options.mode else Proof.MODES:
        output = campaign / mode
        output.mkdir()
        with (output / "build.log").open("w") as log:
            subprocess.run(["cargo", "xtask", "build-test" if mode == "validation" else "build"], cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=600)
        layout = elf_layout(root / "target/x86_64-unknown-none/userspace/genos-shell")
        image_hash = hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest()
        manifest = metadata | {"commit": commit, "source_clean": True, "mode": mode, "shell": layout, "image_sha256": image_hash, "status": "incomplete"}
        try:
            manifest["result"] = boot(root, output, mode, options.timeout)
            if require_clean_source(root) != commit:
                raise ValueError("source changed during pipeline proof")
            manifest["status"] = "passed"
        except Exception as error:
            manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
            raise
        finally:
            manifest["files_sha256"] = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in output.iterdir() if p.is_file()}
            (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"PIPELINES_OK mode={mode} evidence={output}", flush=True)


if __name__ == "__main__":
    main()
