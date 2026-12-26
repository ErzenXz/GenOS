"""Ordered, restartable qualification. Only complete steps can be reused."""
from __future__ import annotations

import fcntl
import hashlib
import json
import os
from pathlib import Path
import resource
import shutil
import signal
import subprocess
import sys
import time

from reference_vm import environment
from test_exception_entry import firmware_path, require_clean_source

ROOT = Path(__file__).resolve().parents[1]
BOOTS = tuple(f"boot-{i:04}" for i in range(1, 1001))
PLANS = {"boots": ("release", *BOOTS), "mixed24": ("release", "mixed24"),
         "mixed72": ("release", "mixed72")}
MAX_INTERRUPTS = 3
# PE/COFF normally includes link time and a per-build CodeView identifier.
RELEASE_ENV = {"CARGO_TARGET_X86_64_UNKNOWN_UEFI_RUSTFLAGS":
               "-Clink-arg=/timestamp:0 -Clink-arg=/debug:none",
               "SOURCE_DATE_EPOCH": "946684800", "TZ": "UTC"}


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, allow_nan=False, separators=(",", ":")).encode()


def save(path, value):
    temp = path.with_suffix(".tmp")
    with temp.open("wb") as stream:
        stream.write(encode(value) + b"\n")
        stream.flush()
        os.fsync(stream.fileno())
    temp.replace(path)


def files(folder):
    result = {}
    for path in sorted(folder.rglob("*")):
        if path.is_symlink():
            raise ValueError("symlink in evidence")
        if path.is_file():
            result[str(path.relative_to(folder))] = sha(path)
    if not result:
        raise ValueError("missing step evidence")
    return result


def seal(index):
    return hashlib.sha256(encode(index)).hexdigest()


def checkpoint(path, index):
    save(path, {"index": index, "sha256": seal(index)})


def verify(path, identity, plan):
    stored = json.loads(path.read_bytes())
    index = stored["index"]
    if stored["sha256"] != seal(index) or index["identity"] != identity:
        raise ValueError("index changed or candidate mismatch")
    if index["plan"] != list(plan) or len(index["steps"]) > len(plan):
        raise ValueError("plan mismatch")
    for n, item in enumerate(index["steps"]):
        folder = path.parent / f"{n:04}-{plan[n]}"
        if item["name"] != plan[n] or folder.is_symlink() or item["files"] != files(folder):
            raise ValueError(f"changed or missing evidence at {plan[n]}")
    if (index["status"] == "passed") != (len(index["steps"]) == len(plan)):
        raise ValueError("false or missing completion")
    return index


def run_series(output, identity, plan, execute, audit=False):
    path = output / "index.json"
    if not audit:
        output.mkdir(parents=True, exist_ok=True)
    with (output / "lock").open("rb" if audit else "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if path.exists() or audit:
            index = verify(path, identity, plan)
            if audit or index["status"] != "incomplete":
                return index
        else:
            if set(output.iterdir()) != {output / "lock"}:
                raise ValueError("missing index in nonempty directory")
            index = {"identity": identity, "plan": list(plan), "steps": [],
                     "status": "incomplete", "interruptions": []}
            checkpoint(path, index)
        for n in range(len(index["steps"]), len(plan)):
            name = plan[n]
            folder = output / f"{n:04}-{name}"
            if folder.exists():
                attempt = len(index["interruptions"])
                if attempt >= MAX_INTERRUPTS:
                    raise ValueError("interruption budget exhausted")
                folder.rename(output / f"interrupted-{attempt}")
                index["interruptions"].append(name)
            folder.mkdir()
            index["current"] = name
            checkpoint(path, index)
            start = time.monotonic()
            try:
                result = execute(name, folder, index)
                save(folder / "result.json", result)
                item = {"name": name, "files": files(folder), "seconds": time.monotonic() - start}
            except Exception as error:
                index.update(status="failed", failure=str(error)[:2048])
                checkpoint(path, index)
                raise
            index["steps"].append(item)
            index.pop("current")
            if n + 1 == len(plan):
                index["status"] = "passed"
            checkpoint(path, index)
            print(f"{name} {n+1}/{len(plan)} sha256={seal(index)}", flush=True)
        return verify(path, identity, plan)


def limit_files():
    # QEMU stderr, UART files and build logs all inherit the ceiling.
    _, hard = resource.getrlimit(resource.RLIMIT_FSIZE)
    cap = 256 << 20
    if hard != resource.RLIM_INFINITY:
        cap = min(cap, hard)
    resource.setrlimit(resource.RLIMIT_FSIZE, (cap, cap))


def command(folder, args, timeout, root=ROOT, *, env=None):
    with (folder / "command.log").open("wb") as log:
        child = subprocess.Popen(args, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT,
                                 start_new_session=True, preexec_fn=limit_files)
        try:
            if child.wait(timeout=timeout):
                raise RuntimeError(f"command failed, see {log.name}")
        except BaseException:
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            child.wait()
            raise
    return {"command": args, "deadline": timeout}


def run(mode, output, audit=False):
    from console_soak import run_console
    output = output.resolve()
    if audit:
        identity = json.loads((output / "index.json").read_text())["index"]["identity"]
    else:
        identity = environment(Path(firmware_path()), ROOT)
        if not identity["reference_environment_match"]:
            raise ValueError("reference environment mismatch")
    identity["commit"] = require_clean_source(ROOT)
    image = output / "0000-release/genos.img"

    def execute(name, folder, index):
        if require_clean_source(ROOT) != identity["commit"]:
            raise ValueError("source changed")
        if name == "release":
            record = command(folder, ["cargo", "xtask", "build-release"], 600, env=os.environ | RELEASE_ENV)
            shutil.copyfile(ROOT / "build/genos.img", image)
            return record | {"environment": RELEASE_ENV, "image_sha256": sha(image)}
        release = json.loads((output / "0000-release/result.json").read_text())
        if sha(image) != release["image_sha256"]:
            raise ValueError("release image changed")
        seconds = {"mixed24": 86400, "mixed72": 259200}.get(name, 0)
        result = run_console(ROOT, folder, seconds, image)
        if sha(image) != release["image_sha256"] or require_clean_source(ROOT) != identity["commit"]:
            raise ValueError("candidate changed during boot")
        return result

    index = run_series(output, identity, PLANS[mode], execute, audit)
    print(f"{mode} status={index['status']} sha256={seal(index)} index={output / 'index.json'}")
    if index["status"] != "passed":
        sys.exit(1)


def compare_builds(output, image=False):
    """Use separate source and target trees, including the Cargo build scripts."""
    import io
    import tarfile
    import tempfile

    commit = require_clean_source(ROOT)
    output.mkdir(parents=True)
    inputs = [".cargo", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "bootloader",
              "kernel", "crates", "userspace", "tools"]
    archive = subprocess.check_output(["git", "archive", commit, *inputs], cwd=ROOT, timeout=30)
    paths = ["target/x86_64-unknown-none/release/kernel",
             "target/x86_64-unknown-uefi/release/bootloader.efi"]
    commands = [["cargo", "build", "--release", "--offline", "--locked", "-p", package, "--target", target]
                for package, target in [("kernel", "x86_64-unknown-none"), ("bootloader", "x86_64-unknown-uefi")]]
    if image:
        paths += ["build/INITRD.GRD", "build/genos.img",
                  "target/x86_64-unknown-none/userspace/genos-init",
                  "target/x86_64-unknown-none/userspace/genos-shell"]
        commands = [["cargo", "run", "--offline", "--locked", "-p", "xtask", "--", "build-release"]]
    report = {"commit": commit, "image": image, "commands": commands, "environment": RELEASE_ENV, "status": "incomplete",
              "archive_sha256": hashlib.sha256(archive).hexdigest(), "artifacts": [],
              "rust": subprocess.check_output(["rustc", "-Vv"], text=True)}
    path = output / "comparison.json"
    save(path, report)
    for attempt in range(2):
        with tempfile.TemporaryDirectory(dir=output) as temp:
            source = Path(temp).resolve()
            with tarfile.open(fileobj=io.BytesIO(archive)) as tree:
                tree.extractall(source, filter="data")
            for i, args in enumerate(commands):
                folder = output / f"build-{attempt+1}-{i+1}"
                folder.mkdir()
                command(folder, args, 600, source, env=os.environ | RELEASE_ENV | {
                    "CARGO_TARGET_DIR": str(source / "target"), "CARGO_NET_OFFLINE": "true",
                    "CARGO_INCREMENTAL": "0"})
            report["artifacts"].append({name: sha(source / name) for name in paths})
            save(path, report)
    if require_clean_source(ROOT) != commit:
        raise ValueError("changed source during build comparison")
    left, right = report["artifacts"]
    report["mismatches"] = [name for name in paths if left[name] != right[name]]
    report["status"] = "failed" if report["mismatches"] else "passed"
    save(path, report)
    print(f"build comparison status={report['status']} report={path}", flush=True)
    if report["mismatches"]:
        raise ValueError("different builds: " + ", ".join(report["mismatches"]))
    return report
