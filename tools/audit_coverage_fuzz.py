#!/usr/bin/env python3
"""Retain and audit compact F6.2 campaign evidence after build cleanup."""
from __future__ import annotations

import argparse
import ast
import re
import hashlib
import json
from pathlib import Path
import subprocess

from test_coverage_fuzz import ROOT, SEEDS, TARGETS, parse_statistics


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def validate(manifest: dict, output: bytes, corpus: dict[str, str], *, seeds_by_target=SEEDS) -> None:
    """Validate identities and exact statistics without trusting a PASS label."""
    target = manifest["target"]
    if (target not in seeds_by_target or manifest["status"] != "pass"
            or manifest["source_dirty"] is not False
            or manifest["runs"] < 10000 or manifest["seed"] != 47454):
        raise ValueError("not a completed clean-source F6.2 campaign")
    stats = parse_statistics(output.decode(), manifest["runs"])
    if any(manifest[key] != value for key, value in stats.items()):
        raise ValueError("manifest statistics disagree with libFuzzer output")
    if stats["new_units_added"] == 0:
        raise ValueError("campaign lacks coverage-selected corpus growth")
    files = manifest["files_sha256"]
    required = {"source.tar", "genos-coverage-fuzz", "runtime/libFuzzer.a",
                "build.log", "run.log"}
    if not required.issubset(files):
        raise ValueError("campaign lacks required original artifacts")
    for field, artifact in (
            ("source_archive_sha256", "source.tar"),
            ("executable_sha256", "genos-coverage-fuzz"),
            ("runtime_archive_sha256", "runtime/libFuzzer.a")):
        if manifest.get(field) != files[artifact]:
            raise ValueError("campaign artifact identity fields disagree")
    if digest(output) != files["run.log"]:
        raise ValueError("run log hash mismatch")
    expected_corpus = {name.removeprefix("corpus/"): value for name, value in files.items()
                       if name.startswith("corpus/")}
    actual_corpus = {}
    for name, encoded in corpus.items():
        if Path(name).name != name:
            raise ValueError("invalid corpus filename")
        data = bytes.fromhex(encoded)
        if len(data) > 65536:
            raise ValueError("corpus exceeds callback budget")
        actual_corpus[name] = digest(data)
    if actual_corpus != expected_corpus:
        raise ValueError("retained corpus is missing, extra or modified")
    seeds = manifest["initial_corpus_sha256"]
    if set(seeds) != set(seeds_by_target[target]):
        raise ValueError("initial corpus does not cover the target's retained seeds")
    for name, sha in seeds.items():
        if actual_corpus.get(name) != sha:
            raise ValueError("initial seed not retained unchanged")
    if any(name.startswith("artifacts/") for name in files):
        raise ValueError("campaign contains an unresolved counterexample")
    command = manifest["command"]
    for flag in (f"-runs={manifest['runs']}", "-seed=47454", "-max_len=65536",
                 "-print_final_stats=1"):
        option = flag.split("=", 1)[0]
        matches = [arg for arg in command
                   if arg == option or arg.startswith(option + "=")]
        if matches != [flag]:
            raise ValueError("campaign command does not match its budget")


def audit(root: Path) -> dict:
    index = json.loads((root / "index.json").read_text())
    revision = index.get("source_revision", "")
    if index["schema_version"] != 1 or not re.fullmatch(r"[a-f0-9]{40}", revision):
        raise ValueError("invalid campaign version or source revision")
    # The archived runner defines that revision's targets and required seeds.
    # Read its literal declarations without importing or executing historical code.
    source = subprocess.check_output(
        ["git", "show", revision + ":tools/test_coverage_fuzz.py"], cwd=ROOT)
    registry = {node.targets[0].id: ast.literal_eval(node.value)
                for node in ast.parse(source).body if isinstance(node, ast.Assign)
                and isinstance(node.targets[0], ast.Name)
                and node.targets[0].id in {"TARGETS", "SEEDS"}}
    targets, seeds = registry["TARGETS"], registry["SEEDS"]
    if set(index["targets"]) != set(targets) or set(seeds) != set(targets):
        raise ValueError("campaign index must cover every target exactly once")
    tree = subprocess.check_output(["git", "rev-parse", revision + "^{tree}"], cwd=ROOT).decode().strip()
    source_sha = digest(subprocess.check_output(["git", "archive", "--format=tar", revision], cwd=ROOT))
    lock = subprocess.check_output(["git", "show", revision + ":tools/coverage-fuzz/runtime-lock.json"], cwd=ROOT)
    runtime_commit = json.loads(lock)["commit"]
    for target in targets:
        item = index["targets"][target]
        data = {}
        for name in ("manifest.json", "run.txt", "corpus.json"):
            raw = (root / target / name).read_bytes()
            if digest(raw) != item["sha256"][name]:
                raise ValueError(f"{target}/{name}: retained hash mismatch")
            data[name] = raw
        manifest = json.loads(data["manifest.json"])
        if (manifest["target"] != target or manifest["source_revision"] != revision
                or manifest["source_tree"] != tree
                or manifest["source_archive_sha256"] != source_sha
                or manifest["runtime_lock_sha256"] != digest(lock)
                or manifest["runtime_commit"] != runtime_commit):
            raise ValueError("campaign source/runtime identity mismatch")
        # Seed identities are checked against the exact tested Git source.
        for name, sha in manifest["initial_corpus_sha256"].items():
            seed = subprocess.check_output(["git", "show", revision + ":tools/parser-stress/corpus/" + name], cwd=ROOT)
            if digest(seed) != sha:
                raise ValueError("campaign seed differs from committed fixture")
        validate(manifest, data["run.txt"], json.loads(data["corpus.json"]), seeds_by_target=seeds)
    return index


def retain(paths: list[Path], root: Path) -> dict:
    records = {}
    revision = None
    for path in paths:
        raw = (path / "manifest.json").read_bytes()
        manifest = json.loads(raw)
        target = manifest["target"]
        if target in records:
            raise ValueError("duplicate target campaign")
        corpus = {file.name: file.read_bytes().hex() for file in sorted((path / "corpus").iterdir())}
        output = (path / "run.log").read_bytes()
        validate(manifest, output, corpus)
        # Verify all original artifacts before discarding regenerable binaries.
        for name, sha in manifest["files_sha256"].items():
            if digest((path / name).read_bytes()) != sha:
                raise ValueError(f"original artifact hash mismatch: {name}")
        if revision is not None and manifest["source_revision"] != revision:
            raise ValueError("campaigns must use one committed source")
        revision = manifest["source_revision"]
        records[target] = {"manifest.json": raw, "run.txt": output,
                           "corpus.json": (json.dumps(corpus, indent=2, sort_keys=True) + "\n").encode()}
    if set(records) != set(TARGETS):
        raise ValueError("missing target campaigns")
    # Refuse overwrite so previous accepted evidence remains available.
    root.mkdir(parents=True, exist_ok=False)
    index = {"schema_version": 1, "source_revision": revision, "targets": {}}
    for target, files in records.items():
        (root / target).mkdir()
        for name, data in files.items():
            (root / target / name).write_bytes(data)
        index["targets"][target] = {"sha256": {name: digest(data) for name, data in files.items()}}
    (root / "index.json").write_text(json.dumps(index, indent=2, sort_keys=True) + "\n")
    return audit(root)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="retained evidence directory")
    parser.add_argument("--retain", nargs="+", type=Path, help="original campaign directories")
    args = parser.parse_args()
    if args.retain:
        index = retain(args.retain, args.root)
    else:
        index = audit(args.root)
    print(f"PASS F6.2 evidence: {len(index['targets'])} targets, exact statistics, corpus and committed-source hashes")


if __name__ == "__main__":
    main()
