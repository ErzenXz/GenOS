#!/usr/bin/env python3
"""Check retained SEC4/SEC5 records and historical/latest source identities."""
import hashlib
import json
from pathlib import Path, PurePosixPath
import subprocess


def main():
    base = Path(__file__).resolve().parent
    index = json.loads((base / "index.json").read_text())
    expected = set()
    for item in index["files"]:
        name = item["path"]
        relative = PurePosixPath(name)
        if relative.is_absolute() or ".." in relative.parts or str(relative) != name:
            raise ValueError("nonlocal evidence path")
        path = base
        for part in relative.parts:
            path = path / part
            if path.is_symlink():
                raise ValueError("symlinked evidence path")
        data = path.read_bytes()
        if len(data) != item["bytes"] or hashlib.sha256(data).hexdigest() != item["sha256"]:
            raise ValueError(f"changed evidence: {name}")
        if name in expected:
            raise ValueError("duplicate evidence identity")
        expected.add(name)
    actual = {str(path.relative_to(base)) for path in base.rglob("*")
              if path.is_file() and path.name != "index.json"}
    if actual != expected:
        raise ValueError("missing or unindexed retained record")
    source = json.loads((base / "source.json").read_text())
    if source["source_commit"] != index["source_commit"]:
        raise ValueError("source identity mismatch")
    root = base.parents[2]
    tracked = set(subprocess.check_output(
        ["git", "ls-files", "--", str(base.relative_to(root))],
        cwd=root, text=True).splitlines())
    if any(str((base / name).relative_to(root)) not in tracked for name in expected):
        raise ValueError("indexed evidence is not retained in git")
    for name, expected_hash in source["sha256"].items():
        data = subprocess.check_output(
            ["git", "show", f"{source['source_commit']}:{name}"], cwd=root)
        if hashlib.sha256(data).hexdigest() != expected_hash:
            raise ValueError(f"historical implementation mismatch: {name}")
    result = json.loads((base / index["historical_result"]).read_text())
    if (result["source_commit"] != source["source_commit"]
            or result["full_exit_code"] != 1 or index["full_regression_passed"]):
        raise ValueError("full result identity/outcome mismatch")
    latest = json.loads((base / index["latest_result"]).read_text())
    if (latest["source_commit"] != index["latest_source_commit"]
            or latest["full_exit_code"] != 0
            or not index["latest_full_regression_passed"]):
        raise ValueError("latest full result identity/outcome mismatch")
    for name, expected_hash in latest["sha256"].items():
        data = subprocess.check_output(
            ["git", "show", f"{latest['source_commit']}:{name}"], cwd=root)
        if hashlib.sha256(data).hexdigest() != expected_hash:
            raise ValueError(f"latest retained implementation mismatch: {name}")
    attempts = index["followup_attempts"]
    if len(attempts) != 2 or index["followup_full_regression_passed"]:
        raise ValueError("follow-up regression status mismatch")
    for record in attempts:
        attempt = json.loads((base / record).read_text())
        if (attempt["source_commit"] != index["followup_source_commit"]
                or attempt["full_exit_code"] != 1
                or not attempt["source_clean_before"]
                or not attempt["source_clean_after"]):
            raise ValueError("follow-up attempt identity/outcome mismatch")
        for name, expected_hash in attempt["sha256"].items():
            data = subprocess.check_output(
                ["git", "show", f"{attempt['source_commit']}:{name}"], cwd=root)
            if hashlib.sha256(data).hexdigest() != expected_hash:
                raise ValueError(f"follow-up implementation mismatch: {name}")
    print(f"Verified {len(expected)} retained records, {len(source['sha256'])} historical "
          f"and {len(latest['sha256'])} latest source hashes.")
    print(f"Historical {source['source_commit'][:7]} full regression failed; "
          f"latest retained {latest['source_commit'][:7]} full regression passed.")
    print(f"Follow-up {index['followup_source_commit'][:7]} has two retained failed "
          "full attempts; no complete full-regression pass.")


if __name__ == "__main__":
    main()
