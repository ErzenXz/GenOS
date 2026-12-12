#!/usr/bin/env python3
"""Exercise the production shell/interpreter against disposable GFS2 fixtures."""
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

BANNER = "GenOS shell - type help to list commands."
VALIDATION_BANNER = "SHELL.ELF ready - filesystem, network, and process control run in Ring 3"
COMMAND_ERROR = "script line 1: command failed; check arguments/storage/rights"
CASES = ("session", "startup", "syntax", "unreadable", "startup-runtime")


def sources(case: str, nonce: str) -> dict[str, bytes | None]:
    if case == "startup":
        # Lowercase spelling proves case-insensitive startup discovery.
        return {"startup.sh": f"cd /USER\nset NAME {nonce}\nwrite CONFIG.TXT ${{NAME}}\necho configured\n".encode()}
    if case == "startup-runtime":
        return {"STARTUP.SH": b"cd /DOES_NOT_EXIST\necho ${UNDEFINED}\n"}
    if case == "syntax":
        return {"STARTUP.SH": b"echo MUST_NOT_EXECUTE\nif\n"}
    if case == "unreadable":
        return {"STARTUP.SH": None}
    if case != "session":
        raise ValueError("unknown scripting case")
    return {
        "OK.SH": (f"# guest script\nset NAME {nonce}\ncd /USER\nwrite RESULT.TXT ${{NAME}}\n"
                  "append RESULT.TXT ' done'\ncat RESULT.TXT\ntouch EMPTY.TXT\nfalse\nif\n"
                  "echo MUST_NOT_EXECUTE\nelse\nrepeat 2\necho loop\nend\nend\npwd\n").encode(),
        "BAD.SH": b"echo MUST_NOT_EXECUTE\nif\n",
        "UNDEF.SH": b"echo ${UNDEFINED}\n",
        "WORK.SH": b"repeat 16\nrepeat 16\ntrue\nend\nend\n",
        "LINES.SH": b"\n" * 65,
        "EXACT.SH": (b"#" + b"x" * 62 + b"\n") * 8,  # exactly 512 bytes
        "FAIL.SH": b"cat /DOES_NOT_EXIST\nif\necho MUST_NOT_EXECUTE\nelse\necho handled\nend\nfalse\n",
    }


def disk_fixture(files: dict[str, bytes | None]) -> bytes:
    """Independent small and extended GFS2 fixture for the reference partition."""
    payload = b"".join(data or b"" for data in files.values())
    large = len(payload) > 17 * 1024 or any(len(data or b"") > 8192 for data in files.values())
    slot = bytearray(40 * 512)
    slot[:4] = b"GFS2"
    struct.pack_into("<HBBQ", slot, 4, 4 if large else 3, len(files), 0xa5, 1)
    cursor = 64
    if len(files) > 30 or len(payload) > 2 << 20:
        raise ValueError("fixture exceeds shared VFS limits")
    for index, (name, data) in enumerate(files.items()):
        path = ("/USER/" + name).encode()
        body = data or b""
        if not 1 <= len(path) <= 64 or len(body) > 1 << 20:
            raise ValueError("fixture exceeds VFS limits")
        if large:
            struct.pack_into("<I", slot, 3072 + 4 * index, len(body))
            body = b""
        entry = struct.pack("<BBH", len(path), 2 if data is None else 1, len(body)) + path + body
        slot[cursor:cursor + len(entry)] = entry
        cursor += len(entry)
    if large:
        for start in range(0, len(payload), 4096):
            digest = 0x811c9dc5
            for byte in payload[start:start + 4096]:
                digest = ((digest ^ byte) * 0x01000193) & 0xffffffff
            struct.pack_into("<I", slot, 4096 + 4 * (start // 4096), digest)
    struct.pack_into("<I", slot, 16, cursor)
    checksum = 0x811c9dc5
    for byte in slot:
        checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
    struct.pack_into("<I", slot, 20, checksum)
    disk = bytearray(8 * 1024 * 1024)
    disk[450] = 0x7f
    struct.pack_into("<II", disk, 454, 64, len(disk) // 512 - 64)
    disk[510:512] = b"\x55\xaa"
    disk[65 * 512:105 * 512] = slot
    if large:
        disk[145 * 512:145 * 512 + len(payload)] = payload
    return bytes(disk)


class Proof:
    def __init__(self, mode: str, case: str, nonce: str):
        if mode not in ("normal", "validation") or case not in CASES:
            raise ValueError("invalid mode/case")
        self.mode = mode
        self.steps: list[tuple[str | None, list[str]]] = [(None, [f"BOOT_MODE {mode}", "PERSISTENT_STORAGE_RESTORED generation=1", "@shell" if mode == "validation" else "GENOS_READY"])]
        if case == "startup":
            self.steps[0][1].extend(["/USER", "file written", "configured"])
        elif case == "startup-runtime":
            self.steps[0][1].extend(["directory unavailable", "/USER/STARTUP.SH", COMMAND_ERROR,
                "/USER/STARTUP.SH", "script line 2: undefined variable or expanded line exceeds 80 bytes"])
        elif case in ("syntax", "unreadable"):
            self.steps[0][1].extend(["/USER/STARTUP.SH", "script line 2: unmatched/duplicate else/end or missing end" if case == "syntax" else "script line 0: cannot read script; check file type/storage"])
        self.steps[0][1].append(BANNER if mode == "normal" else VALIDATION_BANNER)
        if mode == "validation":
            self.steps[0][1].append("GENOS_READY")
        if case == "session":
            self.steps += [("mem", ["@memory", "consistent=yes"])]
            for _ in range(12):  # four file handles: any leaked source/command handle exhausts
                self.steps.append(("source /USER/OK.SH", ["/USER", "file written", "file appended", nonce + " done", "file touched", "loop", "loop", "/USER", "script status=0"]))
            self.steps += [
                ("source /USER/BAD.SH", ["/USER/BAD.SH", "script line 2: unmatched/duplicate else/end or missing end"]),
                ("source /USER/UNDEF.SH", ["/USER/UNDEF.SH", "script line 1: undefined variable or expanded line exceeds 80 bytes"]),
                ("source /USER/WORK.SH", ["/USER/WORK.SH", "script line 3: execution exceeds 256 steps; reduce loops"]),
                ("source /USER/LINES.SH", ["/USER/LINES.SH", "script line 65: script exceeds 64 lines"]),
                ("source /USER/EXACT.SH", ["script status=0"]),
                ("source /USER/FAIL.SH", ["file unavailable", "/USER/FAIL.SH", COMMAND_ERROR, "handled", "script status=1"]),
                ("source /USER", ["/USER", "script line 0: cannot read script; check file type/storage"]),
                ("source /USER/ABSENT.SH", ["/USER/ABSENT.SH", "script line 0: cannot open script; check path and storage"]),
                ("source /USER/OK.SH", ["/USER", "file written", "file appended", nonce + " done", "file touched", "loop", "loop", "/USER", "script status=0"]),
                ("mem", ["@memory", "consistent=yes"]),
            ]
        if case == "startup":
            self.steps += [("pwd", ["/USER"]), ("cat CONFIG.TXT", [nonce])]
        self.steps += [("echo " + nonce, [nonce]), ("pwd", ["/USER" if case in ("session", "startup") else "/"])]
        self.shell_pid = None
        self.guest_ready = False
        self.step = self.reply = 0
        self.baseline = None
        self.reserved = {line for _, replies in self.steps for line in replies}

    @property
    def complete(self):
        return self.step == len(self.steps)

    def observe(self, line: str) -> bytes | None:
        # Validation deliberately faults probes before the actual terminal shell
        # is spawned. The full system gate checks those probes separately.
        if line.startswith("EXCEPTION_FRAME") and self.mode == "validation" and self.shell_pid is None:
            return None
        traced = False
        if self.mode == "validation" and not self.guest_ready and self.shell_pid is not None and line.startswith("USER_CONSOLE_WRITE"):
            match = re.fullmatch(r"USER_CONSOLE_WRITE pid=(\d+) text=(.*)", line)
            if match is None or int(match[1]) != self.shell_pid:
                raise ValueError("malformed or wrong-owner startup output")
            line = match[2]
            traced = True
        if "MUST_NOT_EXECUTE" == line or any(token in line for token in (
                "USER_SHELL_INVALID", "EXCEPTION_FRAME", "EXCEPTION_FATAL", "KERNEL PANIC", "BOOTLOADER_PANIC",
                "RECOVERY_CONSOLE_READY", "userspace lifecycle error", "_FAILED")):
            raise ValueError(f"guest failed: {line}")
        if line.startswith("BOOT_MODE ") and line != f"BOOT_MODE {self.mode}":
            raise ValueError("wrong boot policy")
        if self.complete:
            if line in self.reserved or line.startswith("script "):
                raise ValueError("duplicate evidence after completion")
            return None
        expected = self.steps[self.step][1][self.reply]
        matched = line == expected
        if matched and self.mode == "validation" and self.step == 0 and self.shell_pid is not None and expected != "GENOS_READY" and not traced:
            raise ValueError("startup output lacks authenticated console trace")
        if expected == "@shell":
            match = re.fullmatch(r"USER_SHELL_SPAWN pid=([1-9][0-9]*) task=256 supervisor=0x[0-9a-f]+", line)
            if match:
                self.shell_pid = int(match[1])
                matched = True
        if expected == "@memory" and line.startswith("frames_total="):
            match = re.fullmatch(r"frames_total=(\d+) live=(\d+) free=(\d+)", line)
            if match is None:
                raise ValueError("malformed memory accounting")
            current = tuple(map(int, match.groups()))
            if current[0] != current[1] + current[2] or self.baseline not in (None, current):
                raise ValueError("inconsistent/leaked memory")
            self.baseline = current
            matched = True
        if not matched:
            if line in self.reserved or line.startswith(("script line ", "script status=", "frames_total=")):
                raise ValueError(f"unordered scripting evidence: {line}; expected {expected}")
            return None
        if line == "GENOS_READY":
            self.guest_ready = True
        self.reply += 1
        if self.reply == len(self.steps[self.step][1]):
            self.step += 1
            self.reply = 0
            if not self.complete:
                return (self.steps[self.step][0] + "\r").encode()
        return None


def elf_layout(path: Path) -> dict:
    data = path.read_bytes()
    if data[:7] != b"\x7fELF\x02\x01\x01" or struct.unpack_from("<H", data, 16)[0] != 2:
        raise ValueError("shell must remain static ELF64 ET_EXEC")
    offset = struct.unpack_from("<Q", data, 32)[0]
    count = struct.unpack_from("<H", data, 56)[0]
    headers = [struct.unpack_from("<IIQQQQQQ", data, offset + i * 56) for i in range(count)]
    if len(headers) != 3 or sorted(h[1] for h in headers) != [4, 5, 6] or any(h[0] != 1 for h in headers):
        raise ValueError("unexpected shell segments/dynamic loader")
    # Use the already admitted image slot below the ABI data page for R/NX
    # constants. Executable/writable ceilings and the stack guard stay fixed.
    base = 0x400000000000
    limits = {4: (base + 0x1000, 4096), 6: (base + 0x2000, 4096), 5: (base + 0x3000, 32768)}
    for header in headers:
        address, limit = limits[header[1]]
        if header[3] != address or not 0 < header[6] <= limit or header[5] > header[6]:
            raise ValueError("shell segment address/size budget exceeded")
    sizes = {name: next(h[6] for h in headers if h[1] == flags) for name, flags in (("ro", 4), ("rx", 5), ("rw", 6))}
    sections = struct.unpack_from("<Q", data, 40)[0]
    for index in range(struct.unpack_from("<H", data, 60)[0]):
        kind = struct.unpack_from("<I", data, sections + index * 64 + 4)[0]
        size = struct.unpack_from("<Q", data, sections + index * 64 + 32)[0]
        if kind in (4, 9) and size:
            raise ValueError("unresolved shell relocations")
    return sizes | {"sha256": hashlib.sha256(data).hexdigest()}


def boot(root: Path, evidence: Path, mode: str, case: str, timeout: int) -> dict:
    nonce = "SCRIPT_" + str(time.time_ns())
    files = sources(case, nonce)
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
        proof = Proof(mode, case, nonce)
        queue = Queue()
        started = time.monotonic()
        with (evidence / "serial.log").open("w") as serial, (evidence / "qemu.log").open("wb") as stderr:
            process = subprocess.Popen(args, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr)
            def reader():
                for raw in process.stdout:
                    line = raw.decode(errors="replace").rstrip("\r\n")
                    serial.write(line + "\n")
                    serial.flush()
                    queue.put(line)
                queue.put(None)
            thread = threading.Thread(target=reader, daemon=True)
            thread.start()
            try:
                completed = None
                while time.monotonic() - started < timeout:
                    if process.poll() is not None:
                        raise RuntimeError("QEMU exited before completion")
                    try:
                        line = queue.get(timeout=0.1)
                    except Empty:
                        if completed is not None and time.monotonic() - completed >= 0.5:
                            return {"frame_baseline": proof.baseline, "steps": len(proof.steps), "fixture_sha256": hashlib.sha256(image).hexdigest()}
                        continue
                    if line is None:
                        raise RuntimeError("serial ended before completion")
                    command = proof.observe(line)
                    if command:
                        process.stdin.write(command)
                        process.stdin.flush()
                    if proof.complete and completed is None:
                        completed = time.monotonic()
                raise TimeoutError("scripting proof exceeded deadline")
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
                thread.join(timeout=5)
                if thread.is_alive():
                    raise RuntimeError("serial reader did not stop")
    finally:
        disk.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("normal", "validation"))
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--timeout", type=int, default=90)
    options = parser.parse_args()
    if not 1 <= options.timeout <= 120:
        parser.error("timeout must be 1..120 seconds")
    root = Path(__file__).resolve().parents[1]
    commit = require_clean_source(root)
    campaign = root / "build/scripting-evidence" / str(time.time_ns())
    campaign.mkdir(parents=True)
    metadata = environment(Path(firmware_path()), root)
    if not metadata["reference_environment_match"]:
        raise ValueError("reference environment mismatch")
    for mode in (options.mode,) if options.mode else ("normal", "validation"):
        output = campaign / mode
        output.mkdir()
        with (output / "build.log").open("w") as log:
            subprocess.run(["cargo", "xtask", "build" if mode == "normal" else "build-test"], cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=600)
        layout = elf_layout(root / "target/x86_64-unknown-none/userspace/genos-shell")
        image_hash = hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest()
        for case in (options.case,) if options.case else CASES:
            evidence = output / case
            evidence.mkdir()
            manifest = metadata | {"commit": commit, "source_clean": True, "mode": mode, "case": case, "shell": layout, "image_sha256": image_hash, "status": "incomplete"}
            try:
                manifest["result"] = boot(root, evidence, mode, case, options.timeout)
                if require_clean_source(root) != commit:
                    raise ValueError("source changed during scripting proof")
                manifest["status"] = "passed"
            except Exception as error:
                manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
                raise
            finally:
                manifest["files_sha256"] = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in evidence.iterdir() if p.is_file()}
                (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
            print(f"SCRIPTING_OK mode={mode} case={case} evidence={evidence}", flush=True)


if __name__ == "__main__":
    main()
