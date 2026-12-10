#!/usr/bin/env python3
"""Verify terminal AP startup/parking on a separate, opt-in QEMU profile.

Requires clean committed source; runs dual/quad, capacity refusal and a bounded
report-timeout fixture. No AP scheduling or default-profile SMP is exercised.
"""
from __future__ import annotations

import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import time

from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import firmware_path, replace_once, require_clean_source

CASES = ("dual", "quad", "capacity", "timeout")
PROFILE = "genos-q35-tcg-smp-park-v1"
SUPPRESS = "const SUPPRESS_REPORT: bool = false;"
CPU_COUNTS = {"dual": 2, "quad": 4, "capacity": 8, "timeout": 2}


def patch_fixture(root: Path, case: str) -> str:
    if case not in CASES:
        raise ValueError(f"unknown SMP case: {case}")
    if case != "timeout":
        return ""
    path = root / "kernel/src/smp.rs"
    original = path.read_text()
    modified = replace_once(original, SUPPRESS, "const SUPPRESS_REPORT: bool = true;")
    path.write_text(modified)
    return "".join(difflib.unified_diff(original.splitlines(True), modified.splitlines(True),
                                      fromfile="a/kernel/src/smp.rs", tofile="b/kernel/src/smp.rs"))


def expected_smp(case: str) -> list[str]:
    if case not in CASES:
        raise ValueError(f"unknown SMP case: {case}")
    rejection = "SMP_PARK_REJECTED reason={} resources=retained scheduling=disabled"
    if case == "capacity":
        return [rejection.format("madt")]
    count = CPU_COUNTS[case]
    lines = [f"SMP_DISCOVERED cpus={count} policy=park-only"]
    if case == "timeout":
        return lines + [rejection.format("report-timeout")]
    for slot in range(count - 1):
        # This named QEMU topology assigns BSP ID 0 and consecutive AP IDs.
        lines += [f"SMP_AP_REPORTED slot={slot} apic_id={slot + 1} stack=private "
                  "tables=private root=isolated if=0",
                  f"SMP_AP_PARKED slot={slot} apic_id={slot + 1} scheduling=disabled"]
    return lines + [f"SMP_PARK_READY discovered={count} parked={count - 1} "
                    "active_runtime_cpus=1 resources=permanent"]


def validate_log(log: str, case: str) -> None:
    lines = log.replace("\r", "").splitlines()
    for forbidden in ("KERNEL PANIC", "EXCEPTION_FRAME", "EXCEPTION_FATAL_HALT", "GENOS_READY", "NORMAL_SHELL_READY",
                      "USERMODE_READY", "Triple fault", "CPU Reset", "rebooting"):
        if any(forbidden in line for line in lines):
            raise ValueError(f"unexpected fault, reset or runtime continuation: {forbidden}")
    if lines.count("GenOS kernel entered") != 1:
        raise ValueError("kernel must enter exactly once")
    observed = [line for line in lines if line.startswith("SMP_")
                and not line.startswith("SMP_DISABLED ")]
    if observed != expected_smp(case):
        raise ValueError(f"missing, duplicate, malformed or out-of-order SMP evidence: {observed!r}")
    if lines.index("GenOS kernel entered") > lines.index(expected_smp(case)[0]):
        raise ValueError("SMP evidence precedes kernel entry")


def smp_args(root: Path, case: str) -> list[str]:
    args = qemu_args(4, root=root)
    cpus = CPU_COUNTS[case]
    args[args.index("-smp") + 1] = f"{cpus},sockets=1,cores={cpus},threads=1"
    return args


def boot(root: Path, evidence: Path, case: str, timeout: int) -> None:
    log_path = evidence / "serial.log"
    profile = load_profile(root)
    args = smp_args(root, case) + [
        "-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
        "-drive", profile["boot_drive"] + ",file=build/genos.img", "-net", "none",
        "-display", "none", "-monitor", "none", "-serial", f"file:{log_path}", "-no-reboot"]
    (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
    terminal = expected_smp(case)[-1]
    with (evidence / "qemu.log").open("w") as output:
        process = subprocess.Popen(args, cwd=root, stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(f"QEMU exited/reset unexpectedly: {process.returncode}")
                log = log_path.read_text(errors="replace") if log_path.exists() else ""
                if terminal in log:
                    time.sleep(0.5)
                    if process.poll() is not None:
                        raise RuntimeError("QEMU exited/reset after apparent completion")
                    validate_log(log_path.read_text(errors="replace"), case)
                    return
                time.sleep(0.05)
            raise TimeoutError(f"no terminal {case} evidence within {timeout}s; see {log_path}")
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--timeout", type=int, default=120)
    options = parser.parse_args()
    if sys.version_info < (3, 12):
        parser.error("Python 3.12 or newer is required for filtered source extraction")
    if options.timeout <= 0:
        parser.error("timeout must be positive")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.run(["git", "archive", "--format=tar", commit], cwd=source,
                             stdout=subprocess.PIPE, check=True, timeout=30).stdout
    identity = environment(firmware_path(), source)
    # The frozen one-CPU profile is only the source of machine/tool settings.
    # This separate SMP topology must never claim R1 reference qualification.
    identity.update(execution_profile=PROFILE, reference_environment_match=False)
    identity["reference_mismatches"] = identity["reference_mismatches"] + ["smp_park_profile"]
    run = source / "build/smp-evidence" / str(time.time_ns())
    run.mkdir(parents=True)
    with tempfile.TemporaryDirectory(prefix="genos-smp-") as temporary:
        root = Path(temporary) / "source"
        root.mkdir()
        with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as source_archive:
            source_archive.extractall(root, filter="data")
        built = False
        for case in ([options.case] if options.case else CASES):
            evidence = run / case
            evidence.mkdir()
            manifest = dict(identity, case=case, status="incomplete", commit=commit,
                            source_clean=True, source_archive_sha256=hashlib.sha256(archive).hexdigest(),
                            cpu_count=CPU_COUNTS[case], timeout_seconds=options.timeout)
            try:
                fixture = patch_fixture(root, case)
                (evidence / "fixture.patch").write_text(fixture)
                command = ["cargo", "xtask", "build-smp"]
                (evidence / "build-command.json").write_text(json.dumps(command) + "\n")
                if not built or case == "timeout":
                    build_log = evidence / "build.log"
                    with build_log.open("w") as output:
                        subprocess.run(command, cwd=root, stdout=output, stderr=subprocess.STDOUT,
                                       check=True, timeout=600)
                    built = True
                    manifest["build_reused"] = False
                else:
                    manifest["build_reused"] = True
                manifest["build_log_sha256"] = digest(build_log)
                manifest["build_log_path"] = str(build_log.relative_to(run))
                manifest["image_sha256"] = digest(root / "build/genos.img")
                boot(root, evidence, case, options.timeout)
                manifest["status"] = "passed"
            except Exception as error:
                manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
                raise
            finally:
                for name in ("serial.log", "qemu.log", "build.log", "fixture.patch",
                             "build-command.json", "qemu-command.json"):
                    artifact = evidence / name
                    if artifact.is_file():
                        manifest[name + "_sha256"] = digest(artifact)
                (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
            print(f"SMP_PROBE_OK case={case} evidence={evidence}", flush=True)


if __name__ == "__main__":
    main()
