#!/usr/bin/env python3
"""Validate retained per-site review coverage; never infer a safety verdict."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath

from check_unsafe import ROOT, build_inventory, excluded_directory

TEXT_FIELDS = (
    "caller_obligations", "aliasing_lifetime", "synchronization", "assembly",
    "failure_containment",
)
RECORD_FIELDS = set(TEXT_FIELDS) | {
    "path", "line", "column", "kind", "sha256", "evidence", "disposition",
}


def auxiliary_sources(root: Path) -> list[dict]:
    """Pin FFI implementation/header and linker layout context too."""
    result = []
    for directory, subdirectories, names in os.walk(root, followlinks=False):
        subdirectories[:] = sorted(name for name in subdirectories
                                   if not excluded_directory(root, Path(directory) / name))
        for name in sorted(names):
            path = Path(directory) / name
            if path.suffix in {".c", ".h", ".ld"}:
                relative = path.relative_to(root).as_posix()
                data = local_file(root, relative).read_bytes()
                result.append({"path": relative, "sha256": hashlib.sha256(data).hexdigest()})
    return sorted(result, key=lambda item: item["path"])


def local_file(root: Path, name: str) -> Path:
    if not isinstance(name, str) or not name or "\\" in name:
        raise ValueError("expected a repository-relative file path")
    relative = PurePosixPath(name)
    if relative.is_absolute() or ".." in relative.parts or str(relative) != name:
        raise ValueError(f"nonlocal/noncanonical path: {name}")
    path = root
    for part in relative.parts:
        path = path / part
        if path.is_symlink():
            raise ValueError(f"symlink in review path: {name}")
    if not path.is_file():
        raise ValueError(f"missing review/evidence file: {name}")
    return path


def site_key(site: dict) -> tuple:
    return site["path"], site["line"], site["column"], site["kind"]


def validate(root: Path, manifest: dict, records: list, current: dict) -> int:
    if not isinstance(manifest, dict) or set(manifest) != {
        "schema_version", "source_files", "auxiliary_files", "scope", "record_files",
    } or type(manifest["schema_version"]) is not int or manifest["schema_version"] != 1:
        raise ValueError("invalid review manifest schema")
    if manifest["source_files"] != current["files"] or manifest["scope"] != current["scope"]:
        raise ValueError("review source/caller context changed; review it before refreshing records")
    if manifest["auxiliary_files"] != auxiliary_sources(root):
        raise ValueError("review C/header/linker context changed")
    names = manifest["record_files"]
    if not isinstance(names, list) or not names or any(not isinstance(n, str) for n in names):
        raise ValueError("record_files must be a nonempty file list")
    if len(names) != len(set(names)):
        raise ValueError("duplicate review record file")
    for name in names:
        local_file(root, name)
    if not isinstance(records, list):
        raise ValueError("review records must be an array")
    expected = {site_key(site): site["construct_sha256"] for site in current["sites"]}
    seen = set()
    for record in records:
        if not isinstance(record, dict) or set(record) != RECORD_FIELDS:
            raise ValueError("invalid per-site review schema")
        if any(type(record[field]) is not int or record[field] < 1 for field in ("line", "column")):
            raise ValueError("review location must be positive integer line/column")
        if any(not isinstance(record[field], str) for field in ("path", "kind", "sha256")):
            raise ValueError("invalid review identity")
        key = site_key(record)
        if key in seen:
            raise ValueError(f"duplicate site review: {key}")
        if key not in expected or record["sha256"] != expected[key]:
            raise ValueError(f"stale or unknown site review: {key}")
        seen.add(key)
        for field in TEXT_FIELDS:
            if not isinstance(record[field], str) or not record[field].strip():
                raise ValueError(f"missing {field}: {key}")
        if record["disposition"] not in ("reviewed", "fixed"):
            raise ValueError(f"unresolved site disposition: {key}")
        evidence = record["evidence"]
        if not isinstance(evidence, list) or not evidence:
            raise ValueError(f"missing evidence: {key}")
        for name in evidence:
            local_file(root, name)
    missing = expected.keys() - seen
    if missing:
        raise ValueError(f"missing {len(missing)} site review(s): {sorted(missing)[:3]}")
    return len(seen)


def check(root: Path, manifest_path: Path) -> int:
    manifest = json.loads(manifest_path.read_text())
    if not isinstance(manifest, dict) or not isinstance(manifest.get("record_files"), list):
        raise ValueError("invalid review manifest")
    records = []
    for name in manifest["record_files"]:
        content = json.loads(local_file(root, name).read_text())
        if not isinstance(content, list):
            raise ValueError(f"review records must be an array: {name}")
        records.extend(content)
    return validate(root, manifest, records, build_inventory(root))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    root = args.root.resolve()
    try:
        count = check(root, root / "docs/unsafe-review/manifest.json")
    except (OSError, ValueError, TypeError, KeyError) as error:
        print(f"Unsafe review rejected: {error}")
        return 1
    print(f"Unsafe review coverage matches: {count} individually recorded lexical sites.")
    print("Coverage and source identity do not prove semantic correctness.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
