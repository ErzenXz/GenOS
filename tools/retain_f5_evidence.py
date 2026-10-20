#!/usr/bin/env python3
"""Retain and replay F5 proofs independently of regenerable build output.

Only small raw campaign files are copied; images and temporary build trees are
never retained. Manifests preserve the original source/image/profile identities.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil

import test_fault_containment
import test_input_irq
import test_interrupt_admission
import test_irq_guards
import test_memory_access
from test_cpu_paging import validate_qmp

REQUIRED = {
    "guards": set(test_irq_guards.CASES),
    "containment": {"irq-pf", "irq-nmi", "irq-mce", "exception-pf",
                    "syscall-borrow", "irq-uart-exhaustion"},
    "input": {"input"},
    "memory": {"irq-deferred"},
    "admission": set(test_interrupt_admission.HALTS),
}
VALIDATORS = {
    "guards": test_irq_guards.validate_log,
    "containment": test_fault_containment.validate_log,
    "memory": test_memory_access.validate_log,
    "admission": test_interrupt_admission.validate_log,
}
RAW = {"build.log", "fixture.patch", "qemu-command.json", "qemu.log",
       "qmp.json", "serial.log"}
MAX_FILE_BYTES = 2 * 1024 * 1024


def digest(path: Path) -> str:
    if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_FILE_BYTES:
        raise ValueError(f"missing, linked or oversized artifact: {path}")
    return hashlib.sha256(path.read_bytes()).hexdigest()


def inspect(directory: Path, family: str) -> tuple[str, dict[str, str]]:
    if directory.is_symlink() or family not in REQUIRED:
        raise ValueError("unsupported family or linked campaign")
    digest(directory / "manifest.json")
    manifest = json.loads((directory / "manifest.json").read_text())
    case = manifest.get("case", "input" if family == "input" else None)
    if (manifest.get("status") != "passed" or manifest.get("source_clean") is not True
            or manifest.get("reference_environment_match") is not True
            or manifest.get("reference_profile") != "genos-q35-tcg-v4"
            or not re.fullmatch(r"[0-9a-f]{40}", manifest.get("commit", ""))
            or case not in REQUIRED[family]):
        raise ValueError("unqualified campaign identity/status/profile")
    for identity in ("image_sha256", "fixture_sha256", "firmware_sha256", "profile_sha256"):
        if not re.fullmatch(r"[0-9a-f]{64}", manifest.get(identity, "")):
            raise ValueError("missing image/fixture/environment identity")
    hashes = dict(manifest.get("files_sha256", {}))
    # Containment predates the shared files_sha256 manifest convention.
    if family == "containment":
        hashes.update({name: value for key, value in manifest.items()
                       if key.endswith("_sha256")
                       and (name := key.removesuffix("_sha256")) in RAW | {"registers.log"}})
        hashes["fixture.patch"] = manifest.get("fixture_sha256", "")
    if not RAW <= hashes.keys():
        raise ValueError("manifest omits required raw artifacts")
    for name, expected in hashes.items():
        if Path(name).name != name or not re.fullmatch(r"[0-9a-f]{64}", expected):
            raise ValueError("unsafe artifact name or malformed digest")
        if digest(directory / name) != expected:
            raise ValueError(f"artifact hash mismatch: {name}")
    if hashes["fixture.patch"] != manifest.get("fixture_sha256"):
        raise ValueError("fixture identity mismatch")
    if family == "containment" and case == "irq-uart-exhaustion" and "registers.log" not in hashes:
        raise ValueError("terminal exhaustion lacks register observations")
    serial = (directory / "serial.log").read_text()
    if family == "input":
        test_input_irq.validate_log(serial)
        test_input_irq.validate_qmp(json.loads((directory / "qmp.json").read_text()))
    else:
        VALIDATORS[family](serial, case)
        if family != "containment":
            validate_qmp(json.loads((directory / "qmp.json").read_text()))
    hashes["manifest.json"] = digest(directory / "manifest.json")
    return case, hashes


def retain(source: Path, destination: Path, family: str) -> None:
    case, hashes = inspect(source, family)
    target = destination / family / case
    # Do not overwrite earlier evidence, even if a later run passed too.
    if target.exists():
        raise ValueError(f"evidence already retained: {target}")
    target.mkdir(parents=True)
    try:
        for name in hashes:
            shutil.copyfile(source / name, target / name)
        inspect(target, family)
    except BaseException:
        shutil.rmtree(target)
        raise


def verify(destination: Path) -> int:
    count = 0
    for family, cases in REQUIRED.items():
        directory = destination / family
        if not directory.is_dir() or {path.name for path in directory.iterdir()} != cases:
            raise ValueError(f"incomplete or unexpected {family} evidence")
        for case in sorted(cases):
            actual, _ = inspect(directory / case, family)
            if actual != case:
                raise ValueError("directory/case identity mismatch")
            count += 1
    return count


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--retain", nargs=2, metavar=("FAMILY", "DIRECTORY"), action="append", default=[])
    parser.add_argument("--verify", action="store_true")
    parser.add_argument("--destination", type=Path,
                        default=Path(__file__).resolve().parents[1] / "docs/evidence/f5")
    options = parser.parse_args()
    if not options.retain and not options.verify:
        parser.error("select --retain or --verify")
    for family, directory in options.retain:
        retain(Path(directory), options.destination, family)
    if options.verify:
        print(f"F5_EVIDENCE_OK cases={verify(options.destination)}")


if __name__ == "__main__":
    main()
