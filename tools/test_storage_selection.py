#!/usr/bin/env python3
"""Boot the actual versioned GFS2 selector; never open the normal data image."""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
from queue import Empty, Queue
import subprocess
import tempfile
import threading
import time

from reference_vm import environment
from test_exception_entry import firmware_path, require_clean_source
from test_scripting import disk_fixture


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def boot(root: Path, selection: Path, evidence: Path, payload: str) -> None:
    evidence.mkdir()
    commands = [
        (None, ["BOOT_MODE normal", "PERSISTENT_STORAGE_RESTORED generation=1",
                "PERSISTENT_STORAGE_READ_ONLY", "GenOS shell - type help to list commands.",
                "NORMAL_SHELL_READY"]),
        ("cat /USER/SELECT.TXT", ["genos> cat /USER/SELECT.TXT", payload]),
        ("write /USER/SELECT.TXT denied", ["genos> write /USER/SELECT.TXT denied",
                                            "file change denied; use /USER/FILE"]),
        ("cat /USER/SELECT.TXT", ["genos> cat /USER/SELECT.TXT", payload]),
    ]
    queue = Queue()
    # The Unix CLI execs QEMU, retaining this exact supervised child PID.
    with (evidence / "stderr.txt").open("w") as errors, (evidence / "serial.txt").open("w") as log:
        process = subprocess.Popen([str(root / "target/debug/xtask"), "run-selected", str(selection)],
            cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors)
        def reader():
            for raw in process.stdout:
                line = raw.decode(errors="replace").rstrip("\r\n")
                log.write(line + "\n")
                log.flush()
                queue.put(line)
            queue.put(None)
        thread = threading.Thread(target=reader, daemon=True)
        thread.start()
        deadline = time.monotonic() + 120
        try:
            for command, replies in commands:
                if command is not None:
                    process.stdin.write(command.encode() + b"\r")
                    process.stdin.flush()
                for expected in replies:
                    while True:
                        if time.monotonic() >= deadline:
                            raise TimeoutError(f"selected boot did not reach {expected!r}")
                        try:
                            line = queue.get(timeout=0.1)
                        except Empty:
                            continue
                        if line is None:
                            raise RuntimeError("selected guest stopped before completing proof")
                        if any(token in line for token in ("EXCEPTION_FRAME", "KERNEL PANIC",
                                "BOOTLOADER_PANIC", "EXCEPTION_FATAL", "BOOT_MODE validation",
                                "PERSISTENT_STORAGE_CREATED", "PERSISTENT_STORAGE_UNAVAILABLE")):
                            raise ValueError("unexpected selected boot result: " + line)
                        if line == expected:
                            break
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
            thread.join(timeout=5)
            if thread.is_alive():
                raise RuntimeError("selected boot reader did not terminate")


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    commit = require_clean_source(root)
    evidence = root / "build/storage-selection-evidence" / str(time.time_ns())
    evidence.mkdir(parents=True)
    manifest = {"status": "incomplete", "commit": commit, "source_clean": True,
                **environment(firmware_path(), root)}
    try:
        with tempfile.TemporaryDirectory(prefix="genos-selection-") as temporary:
            directory = Path(temporary)
            source = directory / "source.img"
            # Commas exercise the QEMU key/value filename escaping too.
            old = directory / "old,recovery.img"
            new = directory / "new,recovery.img"
            selection = directory / "selection"
            payload = "selected-" + str(time.time_ns())
            source.write_bytes(disk_fixture({"SELECT.TXT": payload.encode()}))
            def command(arguments):
                result = subprocess.run(["cargo", "xtask", *map(str, arguments)], cwd=root,
                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=60)
                with (evidence / "commands.txt").open("a") as log:
                    log.write(f"command={arguments!r}\n{result.stdout}\nexit={result.returncode}\n")
                result.check_returncode()
            command(["restore-data", source, old])
            command(["restore-data", source, new])
            data = bytearray(new.read_bytes())
            data[-1] ^= 1  # Same recovered data, distinct raw image identity.
            new.write_bytes(data)
            upgraded = directory / "upgraded.img"
            downgraded = directory / "downgraded.img"
            command(["upgrade-gfs2", source, upgraded])
            command(["downgrade-gfs2", upgraded, downgraded])
            images = (source, old, new, upgraded, downgraded)
            initial = {path.name: digest(path) for path in images}
            command(["select-data", source, old, selection])
            boot(root, selection, evidence / "initial", payload)
            command(["select-data", source, new, selection])
            boot(root, selection, evidence / "updated", payload)
            for candidate, phase in ((upgraded, "upgraded"), (downgraded, "downgraded")):
                command(["select-data", source, candidate, selection])
                boot(root, selection, evidence / phase, payload)
            if {path.name: digest(path) for path in images} != initial:
                raise ValueError("selected guest or selector changed retained images")
            manifest["image_sha256"] = initial
            manifest["proof"] = "initial/update real run-selected boots; exact data; denied write; unchanged images"
            # A changed retained source must fail before build or QEMU startup.
            data = bytearray(source.read_bytes())
            data[-1] ^= 1
            source.write_bytes(data)
            refused = subprocess.run(["cargo", "xtask", "run-selected", str(selection)],
                cwd=root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=10)
            (evidence / "refused.txt").write_text(refused.stdout)
            if refused.returncode == 0 or "identity mismatch" not in refused.stdout or "BOOT_MODE" in refused.stdout:
                raise ValueError("changed source was not refused before selected boot")
        if require_clean_source(root) != commit:
            raise ValueError("source changed during selection qualification")
        manifest["status"] = "passed"
    except Exception as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        manifest["artifacts_sha256"] = {str(path.relative_to(evidence)): digest(path)
            for path in sorted(evidence.rglob("*")) if path.is_file()}
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"STORAGE_SELECTION_EVIDENCE status={manifest['status']} evidence={evidence}", flush=True)


if __name__ == "__main__":
    main()
