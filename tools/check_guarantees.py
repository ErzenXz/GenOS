#!/usr/bin/env python3
"""Check F7.2's bounded public-contract evidence map, without promoting open work."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path, PurePosixPath

MODES = {"success", "negative", "exhaustion", "cancellation", "cleanup"}
FAMILIES = {
    "firmware", "handoff", "kernel-elf", "initrd", "cpu", "irq",
    "frames", "user-copy", "heap", "handles-ipc", "spawn", "stored-programs",
    "streams", "supervision", "vfs", "file-tools", "storage", "offline-storage",
    "diagnostics", "network", "dma", "terminal", "pipelines", "scripts",
    "power", "sdk-evidence", "entropy", "framebuffer", "clock", "paths",
    "protection", "boot-policy",
}
MAX_MANIFEST = 2 * 1024 * 1024
MAX_FILE = 16 * 1024 * 1024
MAX_REFERENCES = 8
COUNTEREXAMPLES = {"initrd-prefix", "backward-clock", "cycle-232"}
MAX_COUNTEREXAMPLE_FILES = 32


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def object_pairs(pairs: list[tuple[str, object]]) -> dict:
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate JSON key: {key}")
        result[key] = value
    return result


def read_file(root: Path, name: str) -> bytes:
    require(isinstance(name, str) and bool(name), "missing local path")
    path = PurePosixPath(name)
    require(not path.is_absolute() and str(path) == name, f"noncanonical path: {name}")
    require(not set(path.parts) & {"..", ".git", "build", "target"}, f"unretained path: {name}")
    current = root
    for part in path.parts:
        current /= part
        require(not current.is_symlink(), f"symlink in evidence path: {name}")
    require(current.is_file(), f"missing retained file: {name}")
    require(current.stat().st_size <= MAX_FILE, f"file budget exceeded: {name}")
    with current.open("rb") as stream:
        raw = stream.read(MAX_FILE + 1)
    require(len(raw) <= MAX_FILE, f"file grew beyond budget: {name}")
    return raw


def digest(raw: bytes) -> str:
    return hashlib.sha256(raw).hexdigest()


def revision_file(root: Path, commit: str, name: str) -> bytes:
    result = subprocess.run(
        ["git", "cat-file", "blob", f"{commit}:{name}"], cwd=root,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=10, check=False,
    )
    require(result.returncode == 0, f"cannot replay source {commit}:{name}")
    require(len(result.stdout) <= MAX_FILE, f"revision file budget exceeded: {name}")
    return result.stdout


def production_paths(root: Path) -> list[str]:
    result = subprocess.run(["git", "ls-files", "-z"], cwd=root, check=True,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=10)
    prefixes = ("kernel/", "bootloader/", "crates/abi/", "userspace/",
                "tools/xtask/", "tools/parser-stress/corpus/")
    config = {"Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml",
              "tools/reference-vm.conf", "LICENSE", "docs/SDK.md"}
    return sorted(name for name in result.stdout.decode().split("\0") if name and
                  (name in config or name.startswith(prefixes)))


def check_production(root: Path, production: object, runs: dict, replay, paths) -> str:
    require(isinstance(production, dict), "missing production source closure")
    run, files = production.get("run"), production.get("files")
    require(isinstance(run, str) and run in runs, "unknown production run")
    expected = paths(root)
    require(isinstance(files, dict) and 0 < len(files) <= 2048 and
            set(files) == set(expected), "missing/unknown production source")
    commit = runs[run]["source_commit"]
    for name, sha256 in files.items():
        raw = read_file(root, name)
        require(digest(raw) == sha256 and raw == replay(root, commit, name),
                f"production source changed since execution: {name}")
    return run


def check_observation(key: str, raw: bytes) -> None:
    """Require the observed defect, not merely any failing process exit."""
    text = raw.decode("utf-8")
    if key == "initrd-prefix":
        require(text.splitlines().count(
            "test f72_original_counterexample::malformed_second_record_must_not_publish_valid_first_record ... FAILED") == 1 and
            "malformed archive published a valid prefix\n  left: 1\n right: 0" in text,
            "missing initrd counterexample observation")
    elif key == "backward-clock":
        require(text.splitlines().count(
            "TICK_CLOCK_RESULT before=3 first=1 final=3 first_irqs=1 irqs=3 monotonic=0 fallback_stopped=1 if_enabled=1 if_disabled=1") == 1,
            "missing backward-clock counterexample observation")
    elif key == "cycle-232":
        events = re.findall(r"^LIFECYCLE_CHURN_(BEGIN|CYCLE) cycle=(\d+) .*$", text, re.MULTILINE)
        expected = [(kind, str(cycle)) for cycle in range(1, 232) for kind in ("BEGIN", "CYCLE")]
        expected.append(("BEGIN", "232"))
        require(events == expected and text.count("KERNEL PANIC\nat kernel/src/userspace.rs:6503") == 1 and
                text.index("LIFECYCLE_CHURN_BEGIN cycle=232 ") < text.index("KERNEL PANIC\nat kernel/src/userspace.rs:6503") and
                "LIFECYCLE_CHURN_COMPLETE" not in text,
                "missing ordered cycle-232 counterexample observation")


def check_counterexamples(root: Path, cases: object, replay=revision_file) -> None:
    """Validate failed observations separately; these are never successful proofs."""
    require(isinstance(cases, list) and len(cases) == len(COUNTEREXAMPLES),
            "counterexample count differs")
    require(all(isinstance(case, dict) for case in cases), "malformed counterexample")
    ids = [case.get("id") for case in cases]
    require(all(isinstance(key, str) for key in ids) and
            len(set(ids)) == len(ids) and set(ids) == COUNTEREXAMPLES,
            "missing/duplicate/unknown counterexample")
    for case in cases:
        key = case["id"]
        commit, source = case.get("source_commit"), case.get("source")
        require(isinstance(commit, str) and re.fullmatch(r"[0-9a-f]{40}", commit),
                f"invalid counterexample source: {key}")
        # Validate the source path using the same retained-path policy, but compare
        # the recorded hash to the OLD blob, not today's repaired implementation.
        read_file(root, source)
        require(digest(replay(root, commit, source)) == case.get("source_sha256"),
                f"counterexample source mismatch: {key}")
        raw = read_file(root, case.get("record"))
        require(digest(raw) == case.get("record_sha256"), f"changed counterexample record: {key}")
        record = json.loads(raw, object_pairs_hook=object_pairs)
        require(isinstance(record, dict), f"malformed counterexample record: {key}")
        identity = case.get("identity_field")
        require(identity in {"commit", "source_commit"} and record.get(identity) == commit,
                f"counterexample revision mismatch: {key}")
        outcome = case.get("outcome")
        require(isinstance(outcome, dict), f"missing counterexample outcome: {key}")
        field, value = outcome.get("field"), outcome.get("value")
        require((field == "exit_code" and type(value) is int and 0 < value <= 255) or
                (field == "status" and isinstance(value, str) and value in {"failed", "failed-reproduction", "reproduced-failure"}),
                f"counterexample cannot be a passing run: {key}")
        require(type(record.get(field)) is type(value) and record.get(field) == value,
                f"counterexample outcome mismatch: {key}")
        artifacts = case.get("artifacts")
        require(isinstance(artifacts, list) and 2 <= len(artifacts) <= MAX_COUNTEREXAMPLE_FILES,
                f"counterexample artifact budget: {key}")
        seen, roles, observations, hashes = set(), set(), [], {}
        for entry in artifacts:
            require(isinstance(entry, dict), f"malformed counterexample artifact: {key}")
            path, role = entry.get("path"), entry.get("role")
            require(isinstance(path, str) and path not in seen, f"duplicate counterexample artifact: {key}")
            require(role in {"fixture", "observation", "context"}, f"unknown counterexample artifact role: {key}")
            seen.add(path)
            roles.add(role)
            raw = read_file(root, path)
            require(digest(raw) == entry.get("sha256"), f"changed counterexample artifact: {path}")
            hashes[path] = digest(raw)
            if role == "observation":
                observations.append(raw)
        require({"fixture", "observation"} <= roles, f"missing counterexample fixture/observation: {key}")
        require(len(observations) == 1, f"counterexample observation count: {key}")
        check_observation(key, observations[0])
        manifest = record.get("files_sha256")
        if manifest is not None:
            require(isinstance(manifest, dict), f"malformed counterexample file manifest: {key}")
            base = PurePosixPath(case["record"]).parent
            expected = {str(base / name): sha256 for name, sha256 in manifest.items()}
            require(hashes == expected, f"counterexample file manifest differs: {key}")
        reason = case.get("review")
        require(isinstance(reason, str) and bool(reason.strip()), f"missing counterexample review: {key}")


def check(root: Path, data: dict, *, complete: bool = False, replay=revision_file, paths=production_paths) -> list[str]:
    require(isinstance(data, dict) and data.get("schema_version") == 1, "unsupported map schema")
    require(data.get("roadmap_item") == "F7.2", "wrong roadmap item")
    families = data.get("families")
    require(isinstance(families, list) and len(families) == len(FAMILIES), "family count differs")
    require(all(isinstance(row, dict) for row in families), "malformed family")
    ids = [row.get("id") for row in families]
    require(all(isinstance(key, str) for key in ids), "missing family id")
    require(len(set(ids)) == len(ids) and set(ids) == FAMILIES, "missing/duplicate/unknown family")
    runs, proofs = data.get("runs"), data.get("proofs")
    require(isinstance(runs, dict) and 0 < len(runs) <= 16, "invalid run count")
    require(isinstance(proofs, dict) and 0 < len(proofs) <= 256, "invalid proof count")
    logs = {}
    for key, run in runs.items():
        require(isinstance(run, dict), f"malformed run: {key}")
        commit = run.get("source_commit", "")
        require(isinstance(commit, str) and re.fullmatch(r"[0-9a-f]{40}", commit), f"invalid source: {key}")
        raw = read_file(root, run.get("log"))
        require(digest(raw) == run.get("sha256"), f"changed log: {key}")
        record_raw = read_file(root, run.get("result"))
        require(digest(record_raw) == run.get("result_sha256"), f"changed result: {key}")
        record = json.loads(record_raw, object_pairs_hook=object_pairs)
        require(isinstance(record, dict), f"malformed result: {key}")
        require(record.get("source_commit") == commit, f"result source mismatch: {key}")
        require(type(record.get("exit_code")) is int and record["exit_code"] == 0, f"failed run: {key}")
        require(record.get("source_clean") is True, f"dirty run: {key}")
        logs[key] = raw.decode("utf-8").splitlines()
    production_run = check_production(root, data.get("production"), runs, replay, paths)
    replayed = {}
    for key, proof in proofs.items():
        require(isinstance(proof, dict), f"malformed proof: {key}")
        run = proof.get("run")
        require(isinstance(run, str) and run in runs, f"unknown run: {key}")
        require(run == production_run, f"proof outside production execution: {key}")
        name, source = proof.get("test"), proof.get("source")
        require(isinstance(name, str) and re.fullmatch(r"[A-Za-z0-9_:]+", name), f"invalid test: {key}")
        raw = read_file(root, source)
        commit = runs[run]["source_commit"]
        cache_key = (commit, source)
        if cache_key not in replayed:
            replayed[cache_key] = replay(root, commit, source)
        require(raw == replayed[cache_key], f"source changed since execution: {source} ({key})")
        require(re.search(r"\bfn\s+" + re.escape(name.split("::")[-1]) + r"\s*\(", raw.decode("utf-8")),
                f"test source absent: {key}")
        require(logs[run].count(f"test {name} ... ok") == 1, f"missing/duplicate successful test: {key}")
    check_counterexamples(root, data.get("counterexamples"), replay)
    open_work = []
    used = set()
    for row in families:
        key = row["id"]
        require(isinstance(row.get("guarantee"), str) and bool(row["guarantee"].strip()), f"missing guarantee: {key}")
        read_file(root, row.get("contract"))
        modes = row.get("modes")
        require(isinstance(modes, dict) and set(modes) == MODES, f"missing/unknown mode: {key}")
        for mode, cell in modes.items():
            label = f"{key}/{mode}"
            require(isinstance(cell, dict), f"invalid cell: {label}")
            status, reason = cell.get("status"), cell.get("reason")
            require(isinstance(reason, str) and bool(reason.strip()), f"missing assertion/reason: {label}")
            if status == "evidence":
                refs = cell.get("proofs")
                require(isinstance(refs, list) and 0 < len(refs) <= MAX_REFERENCES, f"reference budget: {label}")
                require(all(isinstance(ref, str) and ref in proofs for ref in refs), f"unknown proof: {label}")
                require(len(set(refs)) == len(refs), f"duplicate proof: {label}")
                used.update(refs)
            elif status == "not-applicable":
                require(mode not in {"success", "negative"} and not cell.get("proofs"), f"invalid N/A: {label}")
            elif status == "open":
                require(not cell.get("proofs"), f"open cell promotes evidence: {label}")
                open_work.append(f"{label}: {reason}")
            else:
                raise ValueError(f"unknown status: {label}")
    require(used == set(proofs), "unreferenced proofs in map")
    reviews = data.get("reviews")
    require(isinstance(reviews, dict) and set(reviews) == {"failures", "unsafe"}, "missing review criteria")
    for key, review in reviews.items():
        require(isinstance(review, dict), f"invalid review: {key}")
        read_file(root, review.get("document"))
        require(review.get("status") in {"evidence", "open"}, f"invalid review status: {key}")
        require(isinstance(review.get("reason"), str) and bool(review["reason"].strip()), f"missing review scope: {key}")
        if review["status"] == "open":
            open_work.append(f"review/{key}: {review['reason']}")
    require(not complete or not open_work, "F7.2 remains open: " + "; ".join(open_work))
    return open_work


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--require-complete", action="store_true", help="also reject explicitly open criteria")
    args = parser.parse_args()
    try:
        raw = read_file(args.root, "docs/F72_GUARANTEES.json")
        require(len(raw) <= MAX_MANIFEST, "manifest budget exceeded")
        data = json.loads(raw, object_pairs_hook=object_pairs)
        remaining = check(args.root, data, complete=args.require_complete)
        print(f"F7.2 map consistent: {len(FAMILIES)} families, {len(data['proofs'])} executed test references")
        print("F7.2 Partial: " + "; ".join(remaining) if remaining else "F7.2 mapped criteria complete")
        return 0
    except (ValueError, OSError, TypeError, subprocess.TimeoutExpired) as error:
        print(f"F7.2 evidence check failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
