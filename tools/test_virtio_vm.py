#!/usr/bin/env python3
"""Isolated modern VirtIO profile matrix; uses only a disposable block backend."""
import argparse
import hashlib
import json
from pathlib import Path
import socket
import subprocess
import tempfile
import time

from reference_vm import environment, load_profile
from test_exception_entry import require_clean_source

ROOT = Path(__file__).resolve().parents[1]
NORMAL = [
    "HVM_BLOCK_IO_OK capacity=4096 read=true write=true flush=true range=denied",
    "HVM_BLOCK_RESTART_OK", "HVM_BLOCK_REMOVE_OK",
    "HVM_CONSOLE_TX_OK", "HVM_CONSOLE_RX_OK",
    "HVM_CONSOLE_TX_OK", "HVM_CONSOLE_RX_OK", "HVM_CONSOLE_RESTART_REMOVE_OK",
    "HVM_LIFECYCLE_TX_FIRST_OK", "HVM_LIFECYCLE_RX_FIRST_OK", "HVM_LIFECYCLE_STOP_OK",
    "HVM_LIFECYCLE_RESTART_TX_OK", "HVM_LIFECYCLE_RESTART_RX_OK", "HVM_LIFECYCLE_REMOVE_DENIAL_OK", "HVM_PROFILE_OK",
]


def check_markers(text, expected):
    lines = text.replace("\r", "").splitlines()
    actual = [line for line in lines if line.startswith("HVM_")]
    if actual != expected:
        raise RuntimeError(f"wrong device trace: expected {expected!r}, got {actual!r}")


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def run_case(case, firmware, evidence, profile):
    with tempfile.TemporaryDirectory(prefix="genos-hvm-") as temp:
        temp = Path(temp)
        disk = temp / "sectors.raw"
        with disk.open("wb") as stream:
            stream.truncate(4096 * 512)
        console_path = temp / "console.sock"
        phase = evidence / case
        phase.mkdir()
        command = ["qemu-system-x86_64"]
        for flag, key in [("-machine", "machine"), ("-cpu", "cpu"), ("-accel", "accel"),
                          ("-m", "memory"), ("-smp", "smp"), ("-boot", "boot_order")]:
            command += [flag, profile[key]]
        block = "virtio-blk-pci,drive=hvm-block,disable-legacy=on,queue-size=8"
        if case == "small-queue":
            block = block.replace("queue-size=8", "queue-size=4")
        if case == "legacy-block":
            block = "virtio-blk-pci,drive=hvm-block,disable-modern=on,disable-legacy=off"
        net = profile["network_device"]
        if case == "network-no-msix":
            net += ",vectors=0"
        command += ["-drive", f"if=pflash,format=raw,readonly=on,file={firmware}",
                    "-drive", f"{profile['boot_drive']},file={ROOT / 'build/genos.img'}",
                    "-device", profile["boot_device"],
                    "-drive", f"if=none,id=hvm-block,format=raw,cache=writeback,file={disk}" +
                    (",readonly=on" if case == "readonly-block" else ""), "-device", block,
                    "-chardev", f"socket,id=hvm-console,path={console_path},server=on,wait=off",
                    "-device", "virtio-serial-pci,id=hvm-serial,disable-legacy=on,max_ports=1",
                    "-device", "virtconsole,chardev=hvm-console,bus=hvm-serial.0",
                    "-netdev", profile["network_backend"], "-device", net,
                    "-display", "none", "-monitor", "none", "-no-reboot",
                    "-serial", f"file:{phase / 'serial.txt'}"]
        (phase / "command.json").write_text(json.dumps(command, indent=2) + "\n")
        expected = NORMAL
        if case in {"readonly-block", "small-queue"}:
            expected = ["HVM_BLOCK_REJECTED", "HVM_PROFILE_FAILED"]
        elif case == "legacy-block":
            expected = ["HVM_BLOCK_ABSENT", "HVM_PROFILE_FAILED"]
        elif case == "network-no-msix":
            expected = NORMAL[:8] + ["HVM_NETWORK_REJECTED"]
        start = time.monotonic()
        peer = None
        received = b""
        exchanged = 0
        with (phase / "qemu.txt").open("wb") as diagnostics:
            process = subprocess.Popen(command, cwd=ROOT, stdout=diagnostics, stderr=subprocess.STDOUT)
            try:
                while time.monotonic() - start < 45:
                    if process.poll() is not None:
                        raise RuntimeError(f"QEMU exited: {process.returncode}")
                    if peer is None and console_path.exists():
                        peer = socket.socket(socket.AF_UNIX)
                        peer.connect(str(console_path))
                        peer.setblocking(False)
                    if peer:
                        try:
                            received += peer.recv(4096)
                        except BlockingIOError:
                            pass
                        for request, reply in [(b"genos-console-first\n", b"host-first\n"),
                                               (b"genos-console-restart\n", b"host-restart\n")][exchanged:]:
                            if received.endswith(request):
                                peer.sendall(reply)
                                exchanged += 1
                                break
                    serial = (phase / "serial.txt").read_text(errors="replace") if (phase / "serial.txt").exists() else ""
                    if any(marker in serial.splitlines() for marker in
                           ["HVM_PROFILE_OK", "HVM_PROFILE_FAILED", "HVM_NETWORK_REJECTED"]):
                        check_markers(serial, expected)
                        if case in {"normal", "network-no-msix"} and exchanged != 2:
                            raise RuntimeError("missing console byte challenge")
                        break
                    time.sleep(0.005)
                else:
                    raise RuntimeError(f"{case}: 45-second device deadline exhausted")
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                if peer:
                    peer.close()
                (phase / "console.txt").write_bytes(received)
        backing = disk.read_bytes()
        if case in {"normal", "network-no-msix"}:
            if backing[3 * 512:4 * 512] != bytes([0xa7]) * 512:
                raise RuntimeError("successful flush absent from host backend")
            if backing[:3 * 512] != bytes(3 * 512) or backing[4 * 512:] != bytes(len(backing) - 4 * 512):
                raise RuntimeError("block write escaped its admitted sector")
        elif any(backing):
            raise RuntimeError("rejected block startup modified backing")
        (phase / "result.json").write_text(json.dumps({"case": case, "passed": True,
            "elapsed_seconds": time.monotonic() - start, "expected_markers": expected,
            "block_sha256": sha(disk), "serial_sha256": sha(phase / "serial.txt"),
            "console_sha256": sha(phase / "console.txt")}, indent=2) + "\n")
        print(f"HVM case={case} passed", flush=True)


def run_matrix(firmware, evidence):
    # The shared helper admits tracked and untracked source only at a commit;
    # ignored, regenerable build artifacts do not dirty that source identity.
    commit = require_clean_source(ROOT)
    evidence.mkdir(parents=True)
    record = {"status": "incomplete", "commit": commit, "dirty": False,
              "source_clean": True, "profile": "genos-modern-virtio-tcg-v1"}
    try:
        record.update(environment(firmware, ROOT))
        if not record["reference_environment_match"]:
            raise ValueError("reference environment mismatch: " +
                             ", ".join(record["reference_mismatches"]))
        profile = load_profile(ROOT)
        record["image_sha256"] = sha(ROOT / "build/genos.img")
        for case in ["normal", "readonly-block", "small-queue", "legacy-block", "network-no-msix"]:
            run_case(case, firmware, evidence, profile)
        if require_clean_source(ROOT) != commit:
            raise ValueError("source changed during VirtIO matrix")
        record["source_clean_after"] = True
        # A concurrent image rebuild or environment/profile replacement cannot
        # be attributed to this matrix's initial pinned identity.
        if sha(ROOT / "build/genos.img") != record["image_sha256"]:
            raise ValueError("image changed during VirtIO matrix")
        after = environment(firmware, ROOT)
        if not after["reference_environment_match"] or after != {
                key: record[key] for key in after}:
            raise ValueError("environment changed during VirtIO matrix")
        record["status"] = "passed"
    except Exception as error:
        record.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        (evidence / "source.json").write_text(json.dumps(record, indent=2) + "\n")
    print(f"HVM matrix passed; evidence={evidence}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--firmware", type=Path, required=True)
    args = parser.parse_args()
    evidence = ROOT / "build/hvm-evidence" / str(time.time_ns())
    run_matrix(args.firmware, evidence)


if __name__ == "__main__":
    main()
