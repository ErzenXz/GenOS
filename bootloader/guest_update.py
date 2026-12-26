"""Disposable, writable ESP campaign. Requires the release build and mtools."""
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
from reference_vm import load_profile, qemu_args
from test_exception_entry import firmware_path

ESP = "::/EFI/GENOS/"
SELECT = "SELECT.BIN"


def run(*args, **kwargs):
    subprocess.run(args, cwd=ROOT, check=True, timeout=300, **kwargs)


def reached(data, choice, stop=False):
    lines = data.splitlines()
    events = [line for line in lines if line.startswith(b"GENOS_AB_")]
    expected = [b"GENOS_AB_" + choice.encode()] if choice else []
    if events != expected:
        if events or b"GENOS_READY" in lines:
            raise RuntimeError(f"unexpected selection {events}, wanted {expected}")
        return False
    if stop:
        return True
    if b"GENOS_READY" not in lines:
        return False
    if expected and lines.index(expected[0]) >= lines.index(b"GENOS_READY"):
        raise RuntimeError("readiness preceded selection")
    return True


def boot(disk, choice, stop=False):
    profile = load_profile()
    # Only this disposable copy must retain firmware writes across host stops.
    drive = profile["boot_drive"].replace("snapshot=on", "snapshot=off")
    if "snapshot=off" not in drive:
        raise RuntimeError("expected explicit writable test drive")
    log = disk.with_suffix(".log")
    log.unlink(missing_ok=True)
    args = qemu_args() + [
        "-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
        "-drive", f"{drive},file={disk}", "-net", "none", "-no-reboot",
        "-display", "none", "-monitor", "none", "-serial", f"file:{log}"]
    with subprocess.Popen(args, cwd=ROOT) as process:
        try:
            deadline = time.monotonic() + 90
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(f"early exit {process.returncode}")
                # A serial read can end in the middle of an event name.
                data = log.read_bytes() if log.exists() else b""
                if reached(data.rpartition(b"\n")[0], choice, stop):
                    print(choice or "legacy", "stopped" if stop else "ready")
                    return
                time.sleep(.05)
            raise TimeoutError(f"missing {choice} or readiness")
        finally:
            if process.poll() is None:
                process.kill()
            process.wait(timeout=10)


def campaign(case):
    with tempfile.TemporaryDirectory(dir=ROOT / "build") as tmp:
        work = Path(tmp)
        disk = work / "boot.img"
        shutil.copyfile(ROOT / "build/genos.img", disk)
        if case == "legacy":
            boot(disk, "")
            return
        shutil.copyfile(ROOT / "target/x86_64-unknown-none/release/kernel", work / "kernel")
        shutil.copyfile(ROOT / "build/INITRD.GRD", work / "initrd")
        run("cargo", "test", "--locked", "--offline", "-p", "xtask",
            "update::tests::update_guest_export_fixture", "--", "--exact",
            env=dict(os.environ, GENOS_AB_TEST_DIR=tmp))
        esp = work / "esp"
        update = ["cargo", "run", "--locked", "--offline", "-p", "xtask", "--", "update"]
        store = work / "store"
        record = esp / SELECT
        token = str(struct.unpack_from("<Q", record.read_bytes(), 8)[0])
        if case == "recover":
            run(*update, "esp-recover", store, esp)
        if case == "corrupt":
            (esp / "TRIAL.IMG").write_bytes(b"truncated")
        for name in ("STABLE.IMG", "TRIAL.IMG", SELECT):
            run("mcopy", "-i", disk, esp / name, ESP + name)
        if case == "recover":
            boot(disk, "STABLE")
        elif case == "corrupt":
            boot(disk, "FALLBACK")
        elif case == "stop":
            boot(disk, "TRIAL", stop=True)
            boot(disk, "FALLBACK")
            boot(disk, "STABLE")
        else:
            boot(disk, "TRIAL")
            for name in ("TRIAL.IMG", SELECT):
                run("mcopy", "-o", "-i", disk, ESP + name, esp / name)
            run(*update, "esp-confirm", store, esp, token)
            run("mcopy", "-o", "-i", disk, record, ESP + SELECT)
            boot(disk, "CONFIRMED")
            run(*update, "confirm", store, token)
            return
        run(*update, "recover", store)


if __name__ == "__main__":
    for scenario in ("legacy", "stop", "confirm", "recover", "corrupt"):
        campaign(scenario)
