#!/usr/bin/env python3
"""Check retained SEC4/SEC5 record identities and exact historical Rust source."""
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
    for name, expected_hash in source["sha256"].items():
        data = subprocess.check_output(
            ["git", "show", f"{source['source_commit']}:{name}"], cwd=root)
        if hashlib.sha256(data).hexdigest() != expected_hash:
            raise ValueError(f"historical implementation mismatch: {name}")
    result = json.loads((base / "result.json").read_text())
    if result["source_commit"] != source["source_commit"] or result["full_exit_code"] != 1:
        raise ValueError("full result identity/outcome mismatch")
    print(f"Verified {len(expected)} retained records and {len(source['sha256'])} source hashes.")
    print("Scoped host checks passed; retained full regression result remains failed.")


if __name__ == "__main__":
    main()
