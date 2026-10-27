#!/usr/bin/env python3
"""Sample real masked Rust syscall dispatch; exclude assembly and deferred work.

The heap fixture covers two caller IF states, admission exhaustion, malformed
unmap denial, successful unmap, exit and exact frame reclamation. TSC cycles
under TCG do not imply a physical-time or complete interrupt-latency bound.
"""
from __future__ import annotations
import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import time
from reference_vm import environment
from test_cpu_paging import boot
from test_exception_entry import firmware_path, replace_once, require_clean_source
import test_irq_guards

CASES = ("observe", "normal", "exceeded")
# Campaign regression cap; observation results must accompany its qualification.
LIMIT = 64_000_000
HALT = "LATENCY_BUDGET_REJECTED kind=syscall policy=halt"
RESULT = "SYSCALL_BUDGET_RESULT"
RECORD = re.compile(r"^SYSCALL_BUDGET_RESULT limit=(\d+) samples=(\d+) max_cycles=(\d+) exceeded=0 reset=1$")


def patch_fixture(root: Path, case: str) -> str:
    if case not in CASES:
        raise ValueError("unknown syscall budget case")
    names = ("kernel/src/main.rs", "kernel/src/userspace.rs", "userspace/init/src/main.rs")
    before = {name: (root / name).read_text() for name in names}
    test_irq_guards.patch_fixture(root, "heap-coordinator")
    path = root / "kernel/src/userspace.rs"
    after = path.read_text()
    limit = 0 if case == "observe" else 1 if case == "exceeded" else LIMIT
    anchor = "pub fn run_heap_coordinator_probe(elf_bytes: &[u8]) {\n"
    after = replace_once(after, anchor, anchor + f"    arch::disable_interrupts();\n    arch::configure_syscall_budget({limit});\n    arch::syscall_latency(true);\n")
    anchor = '    crate::serial::println(""); arch::halt_loop();\n'
    final = r'''    crate::serial::println("");
    let sample = arch::syscall_latency(false);
    let reset = arch::syscall_latency(true);
    crate::serial::print("SYSCALL_BUDGET_RESULT limit=");
    crate::serial::print_u64(sample.limit);
    crate::serial::print(" samples="); crate::serial::print_u64(sample.samples);
    crate::serial::print(" max_cycles="); crate::serial::print_u64(sample.maximum);
    crate::serial::print(" exceeded="); crate::serial::print_u64(sample.exceeded);
    crate::serial::print(" reset=");
    crate::serial::print_u64(u64::from(reset.samples == 0 && reset.maximum == 0
        && reset.exceeded == 0 && reset.limit == sample.limit));
    crate::serial::println(""); arch::halt_loop();
'''
    after = replace_once(after, anchor, final)
    path.write_text(after)
    return "".join("".join(difflib.unified_diff(before[name].splitlines(True),
        (root / name).read_text().splitlines(True), fromfile="a/" + name,
        tofile="b/" + name)) for name in names)


def validate_log(log: str, case: str) -> None:
    if case not in CASES:
        raise ValueError("unknown syscall budget case")
    lines = log.replace("\r", "").splitlines()
    if case != "exceeded":
        records = [line for line in lines if RESULT in line]
        if len(records) != 1 or not (match := RECORD.fullmatch(records[0])):
            raise ValueError("missing or malformed syscall result")
        limit, samples, maximum = map(int, match.groups())
        if (limit != (0 if case == "observe" else LIMIT) or samples != 10
                or maximum == 0 or (limit and maximum > limit) or lines[-1] != records[0]):
            raise ValueError("incorrect syscall accounting, cap or continued execution")
        test_irq_guards.validate_log("\n".join(lines[:-1]) + "\n", "heap-coordinator")
        if any("LATENCY_BUDGET_" in line for line in lines):
            raise ValueError("unexpected refusal")
    else:
        # Require exact boot/window/process order and the instrument's own halt.
        if lines.count(HALT) != 1 or lines[-1] != HALT:
            raise ValueError("missing exact syscall rejection or continued execution")
        if any(RESULT in line or "IRQ_GUARD_HEAP_RESULT" in line for line in lines):
            raise ValueError("workload completed after rejection")
        # A real process must have been loaded before the first sampled dispatch.
        loaded = [line for line in lines if "USER_ELF_LOADED" in line]
        if (len(loaded) != 1
                or not re.fullmatch(r"USER_ELF_LOADED pid=2 root=0x[0-9a-fA-F]+", loaded[0])):
            raise ValueError("missing Ring 3 process")
        proofs = ["BOOT_MODE validation", "BOOT_MEMORY_MAP_VALIDATED",
                  "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
                  "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated", "IRQ_READY",
                  "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx", "IRQ_HARDWARE_ON",
                  "IRQ_GUARD_WINDOW case=heap-coordinator", loaded[0], HALT]
        if any(lines.count(proof) != 1 for proof in proofs):
            raise ValueError("missing or duplicate boot proof")
        if [lines.index(proof) for proof in proofs] != sorted(lines.index(proof) for proof in proofs):
            raise ValueError("reordered syscall proof")
        for line in lines:
            if ("_REJECTED" in line and line != HALT or "USER_FAULT" in line
                    or "PANIC" in line or "GENOS_READY" in line or "IRQ_GUARD_FAILED" in line
                    or "USER_FRAMES_RECLAIMED" in line or "USER_EXIT" in line
                    or "LATENCY_BUDGET_" in line and line != HALT
                    or "EXCEPTION" in line and line not in {
                        "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
                        "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated"}):
                raise ValueError("unexpected fault or foreign refusal")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--timeout", type=int, default=90)
    parser.add_argument("--case", choices=CASES, default="normal")
    options = parser.parse_args()
    if options.timeout <= 0:
        parser.error("positive timeout required")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=source)
    evidence = source / "build/syscall-budget-evidence" / str(time.time_ns())
    evidence.mkdir(parents=True)
    manifest = {"status": "incomplete", "commit": commit, "source_clean": True,
                "archive_sha256": hashlib.sha256(archive).hexdigest(), "scope": __doc__, "case": options.case}
    try:
        manifest.update(environment(firmware_path(), source))
        with tempfile.TemporaryDirectory(prefix="genos-syscall-budget-") as temporary:
            root = Path(temporary) / "source"
            root.mkdir()
            with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tree:
                tree.extractall(root, filter="data")
            fixture = patch_fixture(root, options.case)
            (evidence / "fixture.patch").write_text(fixture)
            manifest["fixture_sha256"] = hashlib.sha256(fixture.encode()).hexdigest()
            with (evidence / "build.log").open("w") as output:
                subprocess.run(["cargo", "xtask", "build-test"], cwd=root, stdout=output,
                               stderr=subprocess.STDOUT, check=True, timeout=600)
            manifest["image_sha256"] = hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest()
            boot(root, evidence, options.timeout, halt_marker=RESULT if options.case != "exceeded" else HALT,
                 validate_serial=lambda log: validate_log(log, options.case))
        manifest["status"] = "passed"
    except BaseException as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        manifest["files_sha256"] = {str(path.relative_to(evidence)): hashlib.sha256(path.read_bytes()).hexdigest()
                                    for path in sorted(evidence.rglob("*")) if path.is_file()}
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"SYSCALL_BUDGET_OK evidence={evidence}")


if __name__ == "__main__":
    main()
