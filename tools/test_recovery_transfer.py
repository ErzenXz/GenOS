#!/usr/bin/env python3
"""Exercise production serial whole-volume transfer with disposable reference disks."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
from queue import Empty, Queue
import re
import struct
import subprocess
import threading
import time

from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import firmware_path, require_clean_source
from test_scripting import disk_fixture

SIZE = 20480
MAX_SIZE = SIZE + (2 << 20)
CASES = ("upgrade", "large", "roundtrip", "failed-flush", "failed-repair", "host-stop")
FLUSH_FAILURE = '''[set-state]
event = "flush_to_disk"
state = "1"
new_state = "2"

[set-state]
event = "flush_to_disk"
state = "2"
new_state = "3"

[inject-error]
event = "flush_to_disk"
state = "3"
errno = "5"
once = "on"
immediately = "off"
'''


def decode_snapshot(data: bytes) -> tuple[int, dict[str, bytes | None]]:
    """Independent bounded GFS2 decoder; never accept an incomplete serial capture."""
    large = data[4:6] == b"\x04\x00"
    if (not SIZE <= len(data) <= MAX_SIZE or data[:4] != b"GFS2" or data[7] != 0xa5
            or not large and (len(data) != SIZE or data[4:6] != b"\x03\x00")):
        raise ValueError("invalid snapshot header/length")
    count = data[6]
    used = struct.unpack_from("<I", data, 16)[0]
    if not 1 <= count <= 30 or not 64 <= used <= (3072 if large else SIZE):
        raise ValueError("invalid snapshot bounds")
    checksum = 0x811c9dc5
    for index, byte in enumerate(data[:SIZE]):
        checksum = ((checksum ^ (0 if 20 <= index < 24 else byte)) * 0x01000193) & 0xffffffff
    if checksum != struct.unpack_from("<I", data, 20)[0]:
        raise ValueError("snapshot checksum mismatch")
    cursor = 64
    payload = 0
    files = {}
    names = set()
    directories = {"/USER"}
    for index in range(count):
        if cursor + 4 > used:
            raise ValueError("truncated entry header")
        length, kind, size = struct.unpack_from("<BBH", data, cursor)
        cursor += 4
        body = struct.unpack_from("<I", data, 3072 + index * 4)[0] if large else size
        start = payload
        payload += body
        if (not 1 <= length <= 64 or kind not in (1, 2) or size > 8192
                or large and (size or body > 1 << 20)
                or payload > (len(data) - SIZE if large else 17 * 1024) or kind == 2 and body):
            raise ValueError("invalid entry bounds/type")
        end = cursor + length + size
        if end > used:
            raise ValueError("truncated entry")
        path = data[cursor:cursor + length].decode("ascii")
        parts = path.split("/")
        parent = path.rsplit("/", 1)[0]
        if not path.startswith("/USER/") or any(not re.fullmatch(r"[A-Za-z0-9._-]+", p) or p in (".", "..") for p in parts[1:]) or path.upper() in names:
            raise ValueError("invalid/duplicate path")
        if parent.upper() not in directories:
            raise ValueError("missing directory parent")
        names.add(path.upper())
        if kind == 2:
            directories.add(path.upper())
        contents = data[SIZE + start:SIZE + payload] if large else data[cursor + length:end]
        files[path] = None if kind == 2 else contents
        cursor = end
    if large:
        if SIZE + payload != len(data):
            raise ValueError("incorrect payload size")
        for offset in range(0, payload, 4096):
            digest = 0x811c9dc5
            for byte in data[SIZE + offset:SIZE + offset + 4096]:
                digest = ((digest ^ byte) * 0x01000193) & 0xffffffff
            if digest != struct.unpack_from("<I", data, 4096 + offset // 1024)[0]:
                raise ValueError("page checksum mismatch")
    if cursor != used:
        raise ValueError("unused entry bytes")
    return struct.unpack_from("<Q", data, 8)[0], files


class Capture:
    def __init__(self):
        self.data = bytearray()
        self.started = self.done = False

    def observe(self, line: str):
        header = re.fullmatch(r"RECOVERY_BACKUP_BEGIN bytes=([1-9][0-9]{4,6})", line)
        if header and not self.started and SIZE <= int(header[1]) <= MAX_SIZE:
            self.size = int(header[1])
            self.started = True
        elif line.startswith("hex=") and self.started and not self.done:
            count = min(32, self.size - len(self.data))
            if len(line) != 4 + count * 2 or re.fullmatch(r"hex=[0-9a-f]+", line) is None:
                raise ValueError("invalid backup hex/length")
            self.data.extend(bytes.fromhex(line[4:]))
        elif line == "RECOVERY_BACKUP_END" and self.started and not self.done:
            if len(self.data) != self.size:
                raise ValueError("incomplete backup")
            decode_snapshot(bytes(self.data))
            self.done = True
        else:
            raise ValueError("unexpected/duplicate backup record")


class Serial:
    def __init__(self, args, root, evidence, timeout):
        self.queue = Queue(maxsize=4096)
        self.stopping = threading.Event()
        self.deadline = time.monotonic() + timeout
        self.log = (evidence / "serial.log").open("w")
        self.errors = (evidence / "qemu.log").open("wb")
        self.process = subprocess.Popen(args, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.errors)
        def read():
            def enqueue(line):
                from queue import Full
                while not self.stopping.is_set():
                    try:
                        self.queue.put(line, timeout=0.1)
                        return
                    except Full:
                        continue
            while not self.stopping.is_set():
                raw = self.process.stdout.readline(4097)
                if not raw or len(raw) > 4096:
                    break
                line = raw.decode(errors="replace").rstrip("\r\n")
                self.log.write(line + "\n")
                self.log.flush()
                enqueue(line)
            enqueue(None)
        self.thread = threading.Thread(target=read, daemon=True)
        self.thread.start()

    def line(self):
        while time.monotonic() < self.deadline:
            try:
                line = self.queue.get(timeout=0.1)
            except Empty:
                continue
            if line is None or self.process.poll() is not None:
                raise RuntimeError("guest stopped before proof completed")
            if any(token in line for token in ("EXCEPTION_FRAME", "KERNEL PANIC", "BOOTLOADER_PANIC", "EXCEPTION_FATAL", "userspace lifecycle error")):
                raise ValueError("unexpected guest fault: " + line)
            return line
        raise TimeoutError("serial transfer deadline exceeded")

    def expect(self, expected):
        while True:
            line = self.line()
            if line == expected:
                return
            if line.startswith(("RECOVERY_", "recovery upload", "recovery authorization", "recovery restore", "recovery repair",
                                "BOOT_MODE ", "PERSISTENT_STORAGE_RESTORED", "NORMAL_SHELL_READY",
                                "SHELL_SESSION_RESTART", "genos> exit 1", "GenOS shell -")):
                raise ValueError(f"unexpected transfer response {line!r}; expected {expected!r}")

    def generation(self, marker):
        while True:
            line = self.line()
            match = re.fullmatch(re.escape(marker) + r" generation=([1-9][0-9]*)", line)
            if match and int(match[1]) <= 0xffffffffffffffff:
                return int(match[1])
            if line.startswith(("RECOVERY_", "recovery write", "recovery upload", "recovery command")):
                raise ValueError("invalid generation response: " + line)

    def command(self, command, reply=None):
        self.process.stdin.write(command.encode() + b"\r")
        self.process.stdin.flush()
        self.expect("recovery> " + command)
        if reply is not None:
            self.expect(reply)

    def enter(self):
        self.expect("BOOT_MODE normal")
        self.expect("RECOVERY_BOUNDARY_OK")
        self.expect("PERSISTENT_STORAGE_RESTORED generation=1")
        self.expect("GenOS shell - type help to list commands.")
        self.expect("NORMAL_SHELL_READY")
        for index in range(4):
            self.process.stdin.write(b"exit 1\r")
            self.process.stdin.flush()
            self.expect("genos> exit 1")
            self.expect("SHELL_SESSION_RESTARTED" if index < 3 else "SHELL_SESSION_RESTART_EXHAUSTED limit=3")
            if index < 3:
                self.expect("GenOS shell - type help to list commands.")
        self.expect("RECOVERY_CONSOLE_READY")

    def backup(self):
        self.command("backup")
        capture = Capture()
        while not capture.done:
            capture.observe(self.line())
        return bytes(capture.data)

    def upload(self, data, partial=False):
        decode_snapshot(data)
        self.command("authorize restore", "recovery authorization=restore once")
        self.command("restore begin" if len(data) == SIZE else f"restore begin {len(data)}", f"recovery upload ready bytes={len(data)}")
        for offset in range(0, 32 if partial else len(data), 32):
            self.command(f"data {offset} {data[offset:offset + 32].hex()}", f"recovery upload bytes={min(offset + 32, len(data))}")

    def export(self, payload):
        self.command("export /USER/PROOF.BIN", f"RECOVERY_EXPORT_BEGIN bytes={len(payload)}")
        for offset in range(0, len(payload), 32):
            self.expect("hex=" + payload[offset:offset + 32].hex())
        self.expect("RECOVERY_EXPORT_END")

    def close(self):
        self.stopping.set()
        self.process.terminate()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=5)
        self.thread.join(timeout=5)
        self.log.close()
        self.errors.close()
        if self.thread.is_alive():
            raise RuntimeError("serial reader did not stop")



def failed_repair(guest, payload, generation):
    guest.command("authorize repair", "recovery authorization=repair once")
    guest.command("repair", "recovery write failed outcome=unknown; prior view retained")
    guest.export(payload)
    guest.command("status", "recovery view=mounted-ram access=readonly")
    guest.expect("commit=unknown")
    guest.expect("view=retained-ram")
    guest.expect("recovery=remount")
    guest.command("help", "recovery: help status ls cat /PATH export /PATH")
    # Failure consumes the first grant; retry must acquire a new one.
    guest.command("repair", "recovery command rejected; type help")
    guest.command("authorize repair", "recovery authorization=repair once")
    guest.command("repair")
    repaired = guest.generation("RECOVERY_REPAIR_OK")
    if repaired <= generation:
        raise ValueError("repair retry did not advance generation")
    guest.command("mount readonly")
    if guest.generation("RECOVERY_MOUNT_READONLY_OK") != repaired:
        raise ValueError("repair retry remount selected a different generation")
    guest.export(payload)
    return repaired


def disk_snapshot(raw, slot):
    start = (65 + 40 * slot) * 512
    record = raw[start:start + SIZE]
    if record[4:6] == b"\x04\x00":
        if record[6] > 30:
            raise ValueError("bad count")
        size = sum(struct.unpack_from("<I", record, 3072 + i * 4)[0] for i in range(record[6]))
        if size > MAX_SIZE - SIZE:
            raise ValueError("bad payload")
        base = (145 + slot * 4096) * 512
        record += raw[base:base + size]
    return decode_snapshot(record)


def boot(root, evidence, case, timeout):
    payload = b"C4_" + str(time.time_ns()).encode() + b"\x00\xff\n"
    fixture = {"PROOF.BIN": payload}
    if case == "large":
        fixture = {"A": bytes(range(256)) * 4096, "Dir": None, "Dir/B": bytes(range(255, -1, -1)) * 4096}
    image = bytearray(disk_fixture(fixture))
    if case == "large":
        image[4241 * 512:8337 * 512] = image[145 * 512:4241 * 512]
    # Two complete slots avoid startup repair I/O; the injected third flush is
    # therefore the restore publication flush after the guest enters recovery.
    image[105 * 512:145 * 512] = image[65 * 512:105 * 512]
    disk = evidence / "data.img"
    disk.write_bytes(image)
    (evidence / "fixture.json").write_text(json.dumps({"payload_hex": payload.hex(), "disk_sha256": hashlib.sha256(image).hexdigest(), "generation": 1}, indent=2) + "\n")
    result = {}
    try:
        profile = load_profile(root)
        backing = str(disk)
        if case in ("failed-flush", "failed-repair"):
            config = evidence / "blkdebug.conf"
            config.write_text(FLUSH_FAILURE)
            backing = f"blkdebug:{config}:{disk}"
        args = qemu_args(root=root) + ["-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
            "-drive", profile["boot_drive"] + ",file=build/genos.img", "-device", profile["storage_controller"],
            "-drive", f"if=none,id=genos-data,format=raw,cache=writeback,file={backing}", "-device", profile["storage_device"],
            "-net", "none", "-display", "none", "-monitor", "none", "-serial", "stdio", "-no-reboot"]
        (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
        guest = Serial(args, root, evidence, timeout)
        try:
            guest.enter()
            backup = guest.backup()
            generation, files = decode_snapshot(backup)
            if list(files.items()) != [("/USER/" + path, body) for path, body in fixture.items()]:
                raise ValueError("backup differs from independently encoded source")
            (evidence / "backup.sha256").write_text(hashlib.sha256(backup).hexdigest() + "\n")
            if case not in ("failed-repair", "large", "upgrade"):
                guest.upload(backup, partial=True)
            if case == "large":
                # Replace the entire view first so a no-op restore cannot pass.
                guest.upload(disk_fixture({"PROOF.BIN": payload})[65 * 512:105 * 512])
                guest.command("restore commit")
                if guest.generation("RECOVERY_RESTORE_OK") != generation + 1:
                    raise ValueError("wrong intermediate generation")
                guest.export(payload)
                guest.upload(backup)
                guest.command("restore commit")
                restored = guest.generation("RECOVERY_RESTORE_OK")
                guest.command("mount readonly")
                if restored != generation + 2 or guest.generation("RECOVERY_MOUNT_READONLY_OK") != restored:
                    raise ValueError("wrong large restore generation")
                current, reopened = decode_snapshot(guest.backup())
                if current != restored or list(reopened.items()) != list(files.items()):
                    raise ValueError("large remount differs")
                result["final_generation"] = restored
            elif case == "upgrade":
                body = bytes(range(256)) * 32 + b"!"
                files = {"/USER/NEW": body}
                incoming = disk_fixture({"NEW": body})
                guest.upload(incoming[65 * 512:105 * 512] + body)
                guest.command("restore commit")
                restored = guest.generation("RECOVERY_RESTORE_OK")
                guest.command("mount readonly")
                if restored != generation + 1 or guest.generation("RECOVERY_MOUNT_READONLY_OK") != restored:
                    raise ValueError("wrong upgraded generation")
                if decode_snapshot(guest.backup()) != (restored, files):
                    raise ValueError("upgrade lost the short final page")
                result["final_generation"] = restored
            elif case == "failed-repair":
                result["final_generation"] = failed_repair(guest, payload, generation)
            elif case == "host-stop":
                # A real host termination while a partial upload is resident;
                # reopen the very same source disk with a new guest below.
                pass
            else:
                guest.process.stdin.write(b"\x03")
                guest.process.stdin.flush()
                guest.export(payload)
                guest.command("help", "recovery: help status ls cat /PATH export /PATH")
                guest.command("restore commit", "recovery command rejected; type help")
                guest.upload(backup, partial=True)
                guest.command("data 0 00", "recovery upload aborted; prior view retained")
                guest.export(payload)
                if case == "failed-flush":
                    # Distinct bytes expose accidental publication into the RAM
                    # view, even if the failed final flush reached the medium.
                    changed = bytearray(backup)
                    index = changed.find(payload)
                    if index < 0:
                        raise ValueError("source payload absent from snapshot")
                    changed[index] ^= 1
                    changed[20:24] = bytes(4)
                    checksum = 0x811c9dc5
                    for byte in changed:
                        checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
                    struct.pack_into("<I", changed, 20, checksum)
                    decode_snapshot(bytes(changed))
                    guest.upload(changed)
                    guest.command("restore commit", "recovery write failed outcome=unknown; prior view retained")
                    guest.export(payload)
                    guest.command("status", "recovery view=mounted-ram access=readonly")
                    guest.expect("commit=unknown")
                    guest.expect("view=retained-ram")
                    guest.expect("recovery=remount")
                guest.upload(backup)
                guest.command("restore commit")
                restored = guest.generation("RECOVERY_RESTORE_OK")
                if restored <= generation:
                    raise ValueError("restore did not advance generation")
                guest.export(payload)
                guest.command("restore commit", "recovery command rejected; type help")
                guest.command("authorize repair", "recovery authorization=repair once")
                guest.command("repair")
                repaired = guest.generation("RECOVERY_REPAIR_OK")
                if repaired <= restored:
                    raise ValueError("repair did not advance generation")
                guest.command("repair", "recovery command rejected; type help")
                guest.command("mount readonly")
                if guest.generation("RECOVERY_MOUNT_READONLY_OK") != repaired:
                    raise ValueError("remount selected a different generation")
                guest.export(payload)
                result["final_generation"] = repaired
        finally:
            guest.close()
        if case == "host-stop":
            restart = evidence / "restart"
            restart.mkdir()
            guest = Serial(args, root, restart, timeout)
            try:
                guest.enter()
                recovered = guest.backup()
                if decode_snapshot(recovered) != (generation, files):
                    raise ValueError("host stop during upload changed source")
                guest.export(payload)
            finally:
                guest.close()
        raw = disk.read_bytes()
        valid = []
        for slot in range(2):
            try:
                valid.append(disk_snapshot(raw, slot))
            except ValueError:
                pass
        if case == "upgrade" and (len(valid) != 2 or any(raw[lba * 512 + 4] != 4 for lba in (65, 105))
                                  or valid[0] != (generation, {"/USER/PROOF.BIN": payload})):
            raise ValueError("missing v4 fallback or stale v3 slot")
        if not valid or max(valid, key=lambda item: item[0])[1] != files or max(item[0] for item in valid) != result.get("final_generation", generation):
            raise ValueError("post-stop selected snapshot differs from source")
        result.update(source_generation=generation, backup_sha256=hashlib.sha256(backup).hexdigest(), selected_generation=max(item[0] for item in valid), source_payload_hex=payload.hex())
        return result
    finally:
        disk.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--no-build", action="store_true")
    options = parser.parse_args()
    if not 1 <= options.timeout <= (3600 if options.case == "large" else 300):
        parser.error("timeout must be 1..300 (large only: 1..3600)")
    root = Path(__file__).resolve().parents[1]
    commit = require_clean_source(root)
    campaign = root / "build/recovery-transfer-evidence" / str(time.time_ns())
    campaign.mkdir(parents=True)
    metadata = environment(Path(firmware_path()), root)
    if not metadata["reference_environment_match"]:
        raise ValueError("reference environment mismatch")
    if not options.no_build:
        with (campaign / "build.log").open("w") as log:
            subprocess.run(["cargo", "xtask", "build"], cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=600)
    for case in (options.case,) if options.case else CASES:
        evidence = campaign / case
        evidence.mkdir()
        manifest = metadata | {"commit": commit, "source_clean": True, "case": case, "image_sha256": hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest(), "status": "incomplete"}
        try:
            manifest["result"] = boot(root, evidence, case, options.timeout)
            if require_clean_source(root) != commit:
                raise ValueError("source changed during transfer proof")
            manifest["status"] = "passed"
        except Exception as error:
            manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
            raise
        finally:
            manifest["files_sha256"] = {str(p.relative_to(evidence)): hashlib.sha256(p.read_bytes()).hexdigest() for p in evidence.rglob("*") if p.is_file()}
            (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"RECOVERY_TRANSFER_OK case={case} evidence={evidence}", flush=True)


if __name__ == "__main__":
    main()
