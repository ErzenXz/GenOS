#!/usr/bin/env python3
"""Retain seeded production storage schedules and independently verify their images."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time


U64_MAX = (1 << 64) - 1
FILTER = "storage_under_test::commit_tests::schedules::seeded_storage_recovery_schedules"
SOURCES = ("kernel/src/storage.rs", "kernel/src/storage_tests.rs",
           "kernel/src/storage_schedule_tests.rs", "kernel/src/vfs.rs",
           "kernel/src/file_tools.rs", "kernel/src/file_tools_tests.rs",
           "kernel/src/vfs_snapshot.rs", "kernel/src/path_policy.rs",
           "tools/xtask/src/main.rs", "tools/test_storage_schedules.py")


def seed_argument(value: str) -> int:
    try:
        seed = int(value, 0)
    except ValueError as error:
        raise argparse.ArgumentTypeError("seed must be an integer") from error
    if not 0 <= seed <= U64_MAX:
        raise argparse.ArgumentTypeError("seed must fit an unsigned 64-bit integer")
    return seed


def cases_argument(value: str) -> int:
    try:
        cases = int(value, 10)
    except ValueError as error:
        raise argparse.ArgumentTypeError("cases must be a decimal integer") from error
    if not 1 <= cases <= 4096:
        raise argparse.ArgumentTypeError("cases must be between 1 and 4096")
    return cases


def hashes(root: Path, paths) -> dict[str, str]:
    return {str(path): hashlib.sha256((root / path).read_bytes()).hexdigest() for path in paths}


def expected_files(seed: int, cases: int) -> set[str]:
    expected = set()
    for offset in range(cases):
        suffix = f"{(seed + offset) & U64_MAX:016x}"
        expected.update((f"schedule-{suffix}.txt", f"trace-{suffix}.txt"))
        for phase in ("first", "second", "success"):
            expected.update(f"schedule-{suffix}-{phase}.{extension}"
                            for extension in ("img", "expected"))
    return expected


def check_files(corpus: Path, seed: int, cases: int) -> None:
    expected = expected_files(seed, cases)
    actual = {str(path.relative_to(corpus)) for path in corpus.rglob("*")}
    if actual != expected:
        raise ValueError(f"schedule corpus mismatch: missing={sorted(expected - actual)} "
                         f"extra={sorted(actual - expected)}")


def run_campaign(root: Path, seed: int, cases: int) -> Path:
    if not 0 <= seed <= U64_MAX or not 1 <= cases <= 4096:
        raise ValueError("invalid seed or case count")
    run = root / "build/storage-schedule-evidence" / str(time.time_ns())
    corpus = run / "corpus"
    corpus.mkdir(parents=True)
    overrides = {"GENOS_STORAGE_CORPUS": str(corpus),
                 "GENOS_STORAGE_SCHEDULE_SEED": str(seed),
                 "GENOS_STORAGE_SCHEDULE_CASES": str(cases)}
    commands = [["cargo", "test", "-p", "kernel", "--lib", FILTER, "--", "--exact", "--nocapture"],
                ["cargo", "xtask", "check-storage-corpus", str(corpus)]]
    manifest = {"version": 1, "generator": "splitmix64-v1", "status": "incomplete",
                "seed": seed, "cases": cases, "commands": commands, "environment": overrides,
                "replay_command": ["python3", "tools/test_storage_schedules.py", "--seed", str(seed),
                                   "--cases", str(cases)]}
    try:
        manifest["commit"] = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
        manifest["dirty"] = bool(subprocess.check_output(
            ["git", "status", "--porcelain"], cwd=root, text=True))
        manifest["source_sha256"] = hashes(root, SOURCES)
        environment = dict(os.environ, **overrides)
        for index, command in enumerate(commands):
            with (run / f"command-{index}.log").open("w") as output:
                subprocess.run(command, cwd=root, env=environment, stdout=output,
                               stderr=subprocess.STDOUT, timeout=180, check=True)
            check_files(corpus, seed, cases)
        if hashes(root, SOURCES) != manifest["source_sha256"]:
            raise ValueError("source changed during storage schedule campaign")
        manifest.update(status="passed", images=3 * cases)
    except Exception as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        manifest["artifacts_sha256"] = hashes(
            run, sorted(path.relative_to(run) for path in run.rglob("*") if path.is_file()))
        (run / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"STORAGE_SCHEDULE_EVIDENCE status={manifest['status']} evidence={run}", flush=True)
    return run


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=seed_argument, default=0)
    parser.add_argument("--cases", type=cases_argument, default=64)
    arguments = parser.parse_args()
    run_campaign(Path(__file__).resolve().parents[1], arguments.seed, arguments.cases)


if __name__ == "__main__":
    main()
