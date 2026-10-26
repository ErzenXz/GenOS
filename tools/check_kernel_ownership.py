#!/usr/bin/env python3
"""Require explicit ownership records for every initialized kernel Rust static.

This conservative lexical check includes feature-gated and test declarations,
and aliases as well as owners. It does not infer interior mutability, cfg reachability
or caller correctness. Extern/linker declarations have no initializer and are
covered by the separate unsafe review. Assembly fields remain caller-review work.
"""
import json
from pathlib import Path

from check_unsafe import ROOT, rust_tokens

CLASSES = {"boot-only", "coordinator-owned", "IRQ-shared", "emergency-safe"}
SCOPES = {"reference", "growth-provider", "smp-park", "hvm-test", "host-test"}


def declarations(source: str) -> set[str]:
    tokens = rust_tokens(source)
    found = set()
    for index, token in enumerate(tokens):
        if token.text != "static" or (index and tokens[index - 1].text == "'"):
            continue
        cursor = index + 1
        if cursor < len(tokens) and tokens[cursor].text == "mut":
            cursor += 1
        if cursor + 1 >= len(tokens) or tokens[cursor + 1].text != ":":
            continue  # A lifetime, not a static declaration.
        name = tokens[cursor].text
        cursor += 2
        # Bracketed array lengths may contain blocks or semicolons. Only an
        # initializer/terminator at the declaration's own depth counts.
        depth = 0
        while cursor < len(tokens):
            word = tokens[cursor].text
            if depth == 0 and word in {"=", ";"}:
                if word == "=":
                    found.add(name)
                break
            if word in {"(", "[", "{"}:
                depth += 1
            elif word in {")", "]", "}"}:
                depth -= 1
            cursor += 1
    return found


def inventory(root: Path) -> set[tuple[str, str]]:
    result = set()
    source = root / "kernel/src"
    for path in sorted(source.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"symlink in kernel source: {path.relative_to(root)}")
        if path.is_file() and path.suffix == ".rs":
            result.update((path.relative_to(root).as_posix(), name)
                          for name in declarations(path.read_text()))
    return result


def validate(root: Path, records: list) -> int:
    if not isinstance(records, list):
        raise ValueError("ownership records must be a list")
    covered = set()
    for record in records:
        if not isinstance(record, dict) or set(record) != {
            "path", "names", "class", "scope", "contract",
        }:
            raise ValueError("invalid ownership record fields")
        if record["class"] not in CLASSES or record["scope"] not in SCOPES:
            raise ValueError("unknown ownership class/scope")
        if not isinstance(record["contract"], str) or not record["contract"].strip():
            raise ValueError("missing ownership contract")
        path = record["path"]
        if not isinstance(path, str) or not path.startswith("kernel/src/"):
            raise ValueError("non-kernel ownership path")
        names = record["names"]
        if not isinstance(names, list) or not names:
            raise ValueError("empty ownership group")
        for name in names:
            if not isinstance(name, str) or not name.isidentifier():
                raise ValueError("invalid static name")
            key = (path, name)
            if key in covered:
                raise ValueError(f"duplicate ownership record: {key}")
            covered.add(key)
    actual = inventory(root)
    if covered != actual:
        raise ValueError(f"ownership drift: missing={sorted(actual - covered)}, "
                         f"stale={sorted(covered - actual)}")
    return len(actual)


def main() -> int:
    try:
        records = json.loads((ROOT / "docs/kernel-ownership.json").read_text())
        count = validate(ROOT, records)
    except (OSError, ValueError, TypeError) as error:
        print(f"Kernel ownership rejected: {error}")
        return 1
    print(f"Kernel ownership records match {count} initialized static names (including aliases/tests).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
