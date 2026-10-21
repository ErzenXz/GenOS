#!/usr/bin/env python3
"""Enforce validation callback regression caps, with actual exceeded-cap halts.

Caps cover the existing sampled Rust callback intervals only. No assembly,
CLI-to-STI, pending-edge-to-entry or physical-time bound is inferred.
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

CASES = ("normal", "exceeded-masked", "exceeded-irq")
HALTS = {"exceeded-masked": "LATENCY_BUDGET_REJECTED kind=masked policy=halt",
         "exceeded-irq": "LATENCY_BUDGET_REJECTED kind=irq policy=halt"}
RESULT = "IRQ_BUDGET_RESULT"
# Conservative regression caps: 64M exceeds the retained 1,608,000 masked
# callback maximum by >32x; 8M exceeds the 140,000 IRQ maximum by >32x.
MASKED = 64_000_000
IRQ = 8_000_000
RECORD = re.compile(r"^IRQ_BUDGET_RESULT masked_limit=64000000 irq_limit=8000000 samples=(\d+) max_cycles=(\d+) exceeded=0$")


def patch_fixture(root: Path, case: str) -> str:
    if case not in CASES:
        raise ValueError('unknown callback budget case')
    path = root / 'kernel/src/main.rs'
    before = path.read_text()
    if 'IRQ_BUDGET_' in before:
        raise ValueError('budget fixture already installed')
    test_irq_guards.patch_fixture(root, 'workload')
    after = path.read_text()
    masked, irq = (1, 0) if case == 'exceeded-masked' else (0, 1) if case == 'exceeded-irq' else (MASKED, IRQ)
    config = f'    arch::disable_interrupts();\n    arch::configure_latency_budgets({masked}, {irq});\n    arch::irq_latency(true);\n    arch::enable_interrupts();\n'
    after = replace_once(after, '    let baseline = memory::allocated_frames();',
                        config + '    let baseline = memory::allocated_frames();')
    final = r'''    serial::println("");
    let sample = cpu::BSP.interrupts.irq_work.snapshot();
    serial::print("IRQ_BUDGET_RESULT masked_limit=64000000 irq_limit=8000000 samples=");
    serial::print_u64(sample.samples);
    serial::print(" max_cycles="); serial::print_u64(sample.maximum);
    serial::print(" exceeded="); serial::print_u64(sample.exceeded);
    serial::println(""); arch::halt_loop();
'''
    after = replace_once(after, '    serial::println(""); arch::halt_loop();\n', final)
    path.write_text(after)
    return ''.join(difflib.unified_diff(before.splitlines(True), after.splitlines(True),
        fromfile='a/kernel/src/main.rs', tofile='b/kernel/src/main.rs'))


def validate_log(log: str, case: str) -> None:
    if case not in CASES:
        raise ValueError('unknown callback budget case')
    lines = log.replace('\r', '').splitlines()
    if case == 'normal':
        records = [line for line in lines if RESULT in line]
        if len(records) != 1 or not (match := RECORD.fullmatch(records[0])):
            raise ValueError('missing or malformed IRQ callback budget proof')
        samples, maximum = map(int, match.groups())
        if samples < 3 or not 0 < maximum <= IRQ or lines[-1] != records[0]:
            raise ValueError('missing IRQ samples, exceeded cap or resumed campaign')
        prefix = '\n'.join(lines[:-1]) + '\n'
        test_irq_guards.validate_log(prefix, 'workload')
        workload = test_irq_guards.RESULT.search(prefix)
        if int(workload.group(2)) > MASKED:
            raise ValueError('exceeded masked callback cap')
        if any('LATENCY_BUDGET_' in line for line in lines):
            raise ValueError('unexpected budget refusal')
    else:
        final = HALTS[case]
        proofs = ['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED', 'IRQ_HARDWARE_ON',
                  'IRQ_GUARD_WINDOW case=workload', final]
        if any(lines.count(proof) != 1 for proof in proofs):
            raise ValueError('missing or duplicate budget refusal')
        if [lines.index(proof) for proof in proofs] != sorted(lines.index(proof) for proof in proofs):
            raise ValueError('unordered budget refusal')
        if lines[lines.index(final) + 1:]:
            raise ValueError('continued after budget refusal')
        for line in lines:
            if 'EXCEPTION' in line and line not in {
                    'EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5',
                    'EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated'}:
                raise ValueError('unexpected exception record')
            if '_REJECTED' in line and line != final:
                raise ValueError('foreign refusal record')
            if 'USER_FAULT' in line:
                raise ValueError('unexpected user fault')
            if 'LATENCY_BUDGET_' in line and line != final:
                raise ValueError('unexpected budget record')
            if any(token in line for token in ('IRQ_GUARD_RESULT', 'IRQ_GUARD_FAILED', 'IRQ_BUDGET_',
                                              'EXCEPTION_FRAME', 'EXCEPTION_TERMINAL', 'PANIC', 'GENOS_READY')):
                raise ValueError('wrong halt or continued workload')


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
    evidence = source / "build/irq-budget-evidence" / str(time.time_ns())
    evidence.mkdir(parents=True)
    manifest = {"status": "incomplete", "commit": commit, "source_clean": True,
                "archive_sha256": hashlib.sha256(archive).hexdigest(), "scope": __doc__, "case": options.case}
    try:
        manifest.update(environment(firmware_path(), source))
        with tempfile.TemporaryDirectory(prefix="genos-irq-budget-") as temporary:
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
            boot(root, evidence, options.timeout, halt_marker=RESULT if options.case == "normal" else HALTS[options.case],
                 validate_serial=lambda log: validate_log(log, options.case))
        manifest["status"] = "passed"
    except BaseException as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        manifest["files_sha256"] = {str(path.relative_to(evidence)): hashlib.sha256(path.read_bytes()).hexdigest()
                                    for path in sorted(evidence.rglob("*")) if path.is_file()}
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"IRQ_BUDGET_OK evidence={evidence}")


if __name__ == "__main__":
    main()
