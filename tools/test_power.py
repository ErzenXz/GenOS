#!/usr/bin/env python3
"""Exercise native shutdown/reboot and final-drain failure on disposable media.

Requires the pinned reference QEMU/firmware and a clean committed tree.
Always builds the normal image from that source before retaining evidence.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
from queue import Empty, Queue
import re
import subprocess
import tempfile
import threading
import time

from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import firmware_path, require_clean_source
from test_kernel_elf import CAPABILITIES_ID, START_ID, QmpMonitor, connect_qmp
from test_scripting import disk_fixture

CASES = ("shutdown", "reboot", "unavailable", "failed-flush")
NETWORK_READY = ["VIRTIO_NET_MSIX_READY vector=48 queues=rx,tx",
                 "FRAME_DEVICE_PINNED device=virtio-rings-rx pages=6",
                 "FRAME_DEVICE_PINNED device=virtio-tx pages=1",
                 "NETWORK_DEVICE_READY driver=virtio-net-pci transport=modern-pci"]
FLUSH_FAILURE = '[inject-error]\nevent = "flush_to_disk"\nerrno = "5"\nonce = "on"\nimmediately = "off"\n'
DIRTY_ID = "genos-power-dirty-unused-sector"
DIRTY_COMMAND = 'qemu-io genos-data "write -q -P 0x5a 8388096 512"'


class Proof:
    """One ordered transcript; power records are never accepted out of phase."""
    def __init__(self, case: str, nonce: str):
        if case not in CASES or not re.fullmatch(r"POWER_[0-9]+", nonce):
            raise ValueError("invalid power case/challenge")
        self.case = case
        self.action = "reboot" if case == "reboot" else "shutdown"
        self.steps = [(None, ["BOOT_MODE normal", "RECOVERY_BOUNDARY_OK"])]
        if case in ("shutdown", "reboot"):
            self.steps[0][1].extend(NETWORK_READY)
        else:
            self.steps[0][1].append("NETWORK_DEVICE_UNAVAILABLE")
        if case != "unavailable":
            self.steps[0][1].append("PERSISTENT_STORAGE_RESTORED generation=1")
        self.steps[0][1].append("NORMAL_SHELL_READY")
        self.steps.append(("run init hold", ["@child"]))
        self.steps.append(("ps", ["@live-child"]))
        if case in ("shutdown", "reboot"):
            self.steps.append((f"write /USER/POWER.TXT {nonce}", ["file written"]))
        self.steps.append((f"echo {nonce}", [nonce]))
        drain = "POWER_STORAGE_UNAVAILABLE" if case == "unavailable" else "POWER_STORAGE_DRAINED"
        records = [f"POWER_REQUEST action={self.action}", "POWER_SERVICES_STOPPED",
                   "POWER_PROCESSES_STOPPED"]
        if case in ("shutdown", "reboot"):
            records.append("FRAME_DEVICE_RETIRED device=virtio-tx reset=true reclaimed=true")
            records.append("FRAME_DEVICE_RETIRED device=virtio-rings-rx reset=true reclaimed=true")
        records.append("POWER_NETWORK_STOPPED")
        if case == "failed-flush":
            records += ["ATA_COMMAND_ERROR phase=complete status=0x41 error=0x4",
                        "POWER_STORAGE_FAILED policy=recovery", "RECOVERY_CONSOLE_READY"]
        else:
            records += [drain, f"POWER_PLATFORM_REQUEST action={self.action}"]
        self.steps.append((self.action, records))
        if case == "reboot":
            # Existing-file `write` acknowledges truncate and then data write,
            # so fixture generation 1 advances twice before the power drain.
            self.steps[-1][1].extend(["BOOT_MODE normal", "RECOVERY_BOUNDARY_OK"] + NETWORK_READY +
                                     ["PERSISTENT_STORAGE_RESTORED generation=3", "NORMAL_SHELL_READY"])
            self.steps.append(("cat /USER/POWER.TXT", [nonce]))
            self.steps.append((f"echo {nonce}_ALIVE", [nonce + "_ALIVE"]))
        elif case == "failed-flush":
            self.steps.append(("status", ["recovery view=mounted-ram access=readonly", "state=readonly",
                                           "commit=unknown", "view=last-acknowledged", "recovery=remount"]))
            self.steps.append(("cat /USER/POWER.TXT", [nonce]))
            self.steps.append(("export /USER/POWER.TXT", [f"RECOVERY_EXPORT_BEGIN bytes={len(nonce)}",
                                                          "hex=" + nonce.encode().hex(), "RECOVERY_EXPORT_END"]))
        self.step = self.reply = 0
        self.reserved = {line for _, records in self.steps for line in records}
        self.child = None
        self.platform_requested = False

    @property
    def complete(self):
        return self.step == len(self.steps)

    def observe(self, line: str) -> bytes | None:
        if any(token in line for token in ("KERNEL PANIC", "BOOTLOADER_PANIC", "EXCEPTION_FATAL", "USER_SHELL_INVALID", "userspace lifecycle error")):
            raise ValueError(f"guest fault: {line}")
        # Initial architectural admission logs contain expected exception probes;
        # subsequent CPU faults can never stand in for the requested transition.
        if self.step > 0 and line.startswith("EXCEPTION_FRAME"):
            raise ValueError("unexpected CPU exception during power proof")
        expected = None if self.complete else self.steps[self.step][1][self.reply]
        matched = line == expected
        if expected == "@child":
            match = re.fullmatch(r"job 1 started task=([1-9][0-9]*) pid=([1-9][0-9]*)", line)
            if match:
                self.child = (match[1], match[2])
                matched = True
        if expected == "@live-child":
            matched = any(line == f"job 1 task={self.child[0]} pid={self.child[1]} {state}"
                          for state in ("ready", "sleeping", "waiting"))
        if not matched:
            if line in self.reserved or line.startswith(("POWER_", "RECOVERY_", "BOOT_MODE ", "NORMAL_SHELL_READY", "NETWORK_DEVICE_", "VIRTIO_NET_MSIX_", "FRAME_DEVICE_", "job 1 ")):
                raise ValueError(f"missing, duplicate or unordered power evidence: {line}; expected {expected}")
            return None
        if line.startswith("POWER_PLATFORM_REQUEST"):
            self.platform_requested = True
        self.reply += 1
        if self.reply == len(self.steps[self.step][1]):
            self.step += 1
            self.reply = 0
            if not self.complete:
                return (self.steps[self.step][0] + "\r").encode()
        return None


def validate_qmp(messages: list[dict], case: str) -> list[dict]:
    """Require native guest events; host quit/reset and exit zero prove nothing."""
    if case not in CASES:
        raise ValueError("unknown power case")
    if not messages or not isinstance(messages[0], dict) or not isinstance(messages[0].get("QMP"), dict):
        raise ValueError("missing QMP greeting")
    if any(not isinstance(m, dict) or sum(key in m for key in ("QMP", "event", "return", "error")) != 1 for m in messages):
        raise ValueError("ambiguous QMP record")
    if sum("QMP" in m for m in messages) != 1 or any("error" in m for m in messages):
        raise ValueError("duplicate greeting/QMP error")
    replies = [(i, m) for i, m in enumerate(messages) if "return" in m]
    identities = [CAPABILITIES_ID, START_ID] + ([DIRTY_ID] if case == "failed-flush" else [])
    if ([m.get("id") for _, m in replies] != identities
            or any(m["return"] != ("" if m.get("id") == DIRTY_ID else {}) for _, m in replies)):
        raise ValueError("incorrect QMP acknowledgements")
    resumes = [i for i, m in enumerate(messages) if m.get("event") == "RESUME"]
    if len(resumes) != 1 or resumes[0] <= replies[0][0]:
        raise ValueError("missing/duplicate/reordered execution")
    terminal = [(i, m) for i, m in enumerate(messages) if m.get("event") in ("SHUTDOWN", "RESET")]
    if any("event" in m and m["event"] not in ("RESUME", "RESET", "SHUTDOWN", "RTC_CHANGE", "BLOCK_IO_ERROR") for m in messages):
        raise ValueError("unexpected QEMU stop/fault")
    for record in messages:
        if record.get("event") == "RTC_CHANGE":
            data = record.get("data")
            if (not isinstance(data, dict) or type(data.get("offset")) is not int
                    or not isinstance(data.get("qom-path"), str) or not data["qom-path"].endswith("/rtc")):
                raise ValueError("malformed RTC diagnostic")
    errors = [(i, m) for i, m in enumerate(messages) if m.get("event") == "BLOCK_IO_ERROR"]
    if case == "failed-flush":
        if len(errors) != 1 or errors[0][0] <= replies[-1][0]:
            raise ValueError("missing, duplicate or premature injected device error")
        data = errors[0][1].get("data")
        if (not isinstance(data, dict) or data.get("device") != "genos-data"
                or data.get("nospace") is not False or data.get("operation") != "write"
                or data.get("action") != "report" or data.get("reason") != "Input/output error"):
            raise ValueError("wrong device error outcome")
    elif errors:
        raise ValueError("unexpected device error during successful power operation")
    if case == "failed-flush":
        if terminal:
            raise ValueError("failed drain reached platform power operation")
        return []
    event, reason = ("RESET", "guest-reset") if case == "reboot" else ("SHUTDOWN", "guest-shutdown")
    if len(terminal) != 1:
        raise ValueError("missing/duplicate platform event")
    at, record = terminal[0]
    data = record.get("data")
    if record["event"] != event or not isinstance(data, dict) or data.get("guest") is not True or data.get("reason") != reason:
        raise ValueError("platform event is not the requested native guest action")
    if at <= max(replies[-1][0], resumes[0]):
        raise ValueError("platform event preceded execution")
    return [record]


def dirty_unused_sector(monitor: QmpMonitor, deadline: float) -> None:
    """Force the next flush through QEMU's clean-generation optimization.

    Only the last unused sector of the disposable image changes. Guest snapshot
    bytes stay intact; no unacknowledged filesystem mutation is introduced.
    """
    wire = (json.dumps({"execute": "human-monitor-command", "id": DIRTY_ID,
                        "arguments": {"command-line": DIRTY_COMMAND}}) + "\n").encode()
    monitor.sent.write(wire)
    monitor.sent.flush()
    monitor.connection.settimeout(min(1.0, max(0.001, deadline - time.monotonic())))
    monitor.connection.sendall(wire)
    while True:
        record = monitor.read(deadline)
        if record is None:
            raise ValueError("QMP disconnected before unused-sector preparation")
        if "event" in record:
            continue
        if record != {"return": "", "id": DIRTY_ID}:
            raise ValueError("unused-sector preparation failed or mismatched acknowledgement")
        return


def boot(root: Path, evidence: Path, case: str, timeout: int) -> dict:
    nonce = "POWER_" + str(time.time_ns())
    proof = Proof(case, nonce)
    disk = evidence / "data.img"
    fixture = disk_fixture({"POWER.TXT": nonce.encode() if case == "failed-flush" else b"BEFORE_POWER_MUTATION"})
    disk.write_bytes(fixture)
    profile = load_profile(root)
    try:
        with tempfile.TemporaryDirectory(prefix="genos-power-", dir="/tmp") as temporary:
            qmp_path = Path(temporary) / "qmp"
            args = qemu_args(root=root) + ["-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
                "-drive", profile["boot_drive"] + ",file=build/genos.img", "-net", "none", "-display", "none",
                "-monitor", "none", "-serial", "stdio", "-S", "-qmp", f"unix:{qmp_path},server=on,wait=off"]
            if case in ("shutdown", "reboot"):
                args += ["-netdev", profile["network_backend"], "-device", profile["network_device"]]
            if case != "unavailable":
                disk_path = str(disk)
                if case == "failed-flush":
                    config = evidence / "blkdebug.conf"
                    config.write_text(FLUSH_FAILURE)
                    disk_path = f"blkdebug:{config}:{disk}"
                args += ["-device", profile["storage_controller"], "-drive", f"if=none,id=genos-data,format=raw,file={disk_path}", "-device", profile["storage_device"]]
            (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
            (evidence / "challenge.json").write_text(json.dumps({"nonce": nonce, "case": case}) + "\n")
            queue = Queue(maxsize=4096)
            with ((evidence / "serial.log").open("w") as serial, (evidence / "qemu.log").open("wb") as stderr,
                  (evidence / "qmp.log").open("wb") as received, (evidence / "qmp-commands.log").open("wb") as sent):
                process = subprocess.Popen(args, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr)
                connection = None
                thread = None
                reader_failed = []
                def reader():
                    try:
                        total = 0
                        for raw in process.stdout:
                            total += len(raw)
                            if len(raw) > 65536 or total > 4 * 1024 * 1024:
                                raise ValueError("serial exceeded evidence budget")
                            line = raw.decode(errors="replace").rstrip("\r\n")
                            serial.write(line + "\n")
                            serial.flush()
                            queue.put_nowait(line)
                    except Exception as error:
                        reader_failed.append(error)
                try:
                    deadline = time.monotonic() + timeout
                    connection = connect_qmp(qmp_path, process, deadline)
                    monitor = QmpMonitor(connection, received, sent)
                    monitor.start(deadline)
                    thread = threading.Thread(target=reader, daemon=True)
                    thread.start()
                    completed = None
                    eof = False
                    while time.monotonic() < deadline:
                        if reader_failed:
                            raise reader_failed[0]
                        # Drain serial before observing QMP: different pipes have
                        # no shared host delivery ordering. Validate each stream.
                        while True:
                            try:
                                line = queue.get_nowait()
                            except Empty:
                                break
                            command = proof.observe(line)
                            if command:
                                if case == "failed-flush" and command == b"shutdown\r":
                                    dirty_unused_sector(monitor, deadline)
                                    prepared = disk.read_bytes()
                                    if prepared[:-512] != fixture[:-512] or prepared[-512:] != bytes([0x5a]) * 512:
                                        raise ValueError("unused-sector preparation changed snapshot or failed")
                                process.stdin.write(command)
                                process.stdin.flush()
                        if not eof:
                            try:
                                record = monitor.read(min(deadline, time.monotonic() + 0.02))
                                eof = record is None
                            except TimeoutError:
                                pass
                        status = process.poll()
                        if proof.complete and completed is None:
                            completed = time.monotonic()
                        if case in ("shutdown", "unavailable") and status is not None and thread is not None and not thread.is_alive() and queue.empty():
                            if status != 0 or not proof.complete:
                                raise RuntimeError(f"guest exited prematurely/abnormally: {status}; step={proof.step} reply={proof.reply}")
                            if not eof:
                                continue
                            return {"events": validate_qmp(monitor.messages, case), "fixture_sha256": hashlib.sha256(fixture).hexdigest(), "challenge": nonce}
                        if case in ("reboot", "failed-flush") and completed is not None and time.monotonic() - completed >= 0.5:
                            if status is not None or eof:
                                raise RuntimeError("guest did not remain usable after transition")
                            return {"events": validate_qmp(monitor.messages, case), "fixture_sha256": hashlib.sha256(fixture).hexdigest(), "challenge": nonce}
                        if status is not None and case in ("reboot", "failed-flush"):
                            raise RuntimeError("QEMU exited during continuing-guest proof")
                        if eof and status is None:
                            time.sleep(0.01)
                    raise TimeoutError(f"power proof deadline exceeded; step={proof.step} reply={proof.reply}")
                finally:
                    if connection is not None:
                        connection.close()
                    if process.poll() is None:
                        process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=5)
                    if thread is not None:
                        thread.join(timeout=5)
                        if thread.is_alive():
                            raise RuntimeError("serial reader failed to stop")
    finally:
        disk.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--timeout", type=int, default=90)
    options = parser.parse_args()
    if not 1 <= options.timeout <= 120:
        parser.error("timeout must be 1..120 seconds")
    root = Path(__file__).resolve().parents[1]
    commit = require_clean_source(root)
    campaign = root / "build/power-evidence" / str(time.time_ns())
    campaign.mkdir(parents=True)
    metadata = environment(Path(firmware_path()), root)
    if not metadata["reference_environment_match"]:
        raise ValueError("reference environment mismatch")
    with (campaign / "build.log").open("w") as log:
        subprocess.run(["cargo", "xtask", "build"], cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=600)
    metadata.update(commit=commit, source_clean=True, mode="normal", image_sha256=hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest())
    for case in (options.case,) if options.case else CASES:
        evidence = campaign / case
        evidence.mkdir()
        manifest = metadata | {"case": case, "status": "incomplete"}
        try:
            manifest["result"] = boot(root, evidence, case, options.timeout)
            if require_clean_source(root) != commit:
                raise ValueError("source changed during power proof")
            manifest["status"] = "passed"
        except Exception as error:
            manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
            raise
        finally:
            manifest["files_sha256"] = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in evidence.iterdir() if p.is_file()}
            (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"POWER_OK case={case} evidence={evidence}", flush=True)


if __name__ == "__main__":
    main()
