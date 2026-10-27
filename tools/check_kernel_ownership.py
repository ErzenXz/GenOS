#!/usr/bin/env python3
"""Require explicit ownership records for every initialized kernel Rust static.

This conservative lexical check includes feature-gated and test declarations,
and aliases as well as owners. It does not infer interior mutability, cfg reachability
or caller correctness. Extern/linker declarations have no initializer and are
covered by the separate unsafe review. Macro static declarations refuse rather
than assuming one lexical declaration means one expansion. Assembly fields remain
caller-review work.
"""
from collections import Counter
import json
from pathlib import Path

from check_unsafe import ROOT, rust_tokens

CLASSES = {"boot-only", "coordinator-owned", "IRQ-shared", "emergency-safe"}
SCOPES = {"reference", "growth-provider", "smp-park", "hvm-test", "host-test"}


def declarations(source: str) -> Counter:
    tokens = rust_tokens(source)
    found = Counter()
    macro_tokens = set()
    for index, token in enumerate(tokens):
        if (token.text == "!" and index and tokens[index - 1].text.isidentifier()
                and index + 1 < len(tokens)
                and tokens[index + 1].text in {"{", "(", "["}):
            cursor = index + 1  # Include forwarded items in invocation arguments.
        elif (token.text == "macro_rules" and index + 1 < len(tokens)
                and tokens[index + 1].text == "!"):
            cursor = index + 3  # macro_rules ! name { ... }
        else:
            continue
        if cursor >= len(tokens) or tokens[cursor].text not in {"{", "(", "["}:
            raise ValueError("unrecognized macro definition")
        depth = 0
        while cursor < len(tokens):
            word = tokens[cursor].text
            macro_tokens.add(cursor)
            if word in {"{", "(", "["}:
                depth += 1
            elif word in {"}", ")", "]"}:
                depth -= 1
                if depth == 0:
                    break
            cursor += 1
    for index, token in enumerate(tokens):
        if token.text != "static" or (index and tokens[index - 1].text == "'"):
            continue
        if index in macro_tokens:
            raise ValueError("macro-generated static declaration requires explicit ownership review")
        cursor = index + 1
        if cursor < len(tokens) and tokens[cursor].text == "mut":
            cursor += 1
        if (cursor + 1 >= len(tokens) or not tokens[cursor].text.isidentifier()
                or tokens[cursor + 1].text != ":"):
            # Unrecognized syntax must not manufacture an unrecorded root.
            raise ValueError("nonliteral/unrecognized static declaration")
        name = tokens[cursor].text
        cursor += 2
        # Bracketed array lengths may contain blocks or semicolons. Only an
        # initializer/terminator at the declaration's own depth counts.
        depth = 0
        while cursor < len(tokens):
            word = tokens[cursor].text
            if depth == 0 and word in {"=", ";"}:
                if word == "=":
                    found[name] += 1
                break
            if word in {"(", "[", "{"}:
                depth += 1
            elif word in {")", "]", "}"}:
                depth -= 1
            cursor += 1
    return found


def inventory(root: Path) -> Counter:
    result = Counter()
    source = root / "kernel/src"
    for path in sorted(source.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"symlink in kernel source: {path.relative_to(root)}")
        if path.is_file() and path.suffix == ".rs":
            try:
                names = declarations(path.read_text())
            except ValueError as error:
                raise ValueError(f"{path.relative_to(root)}: {error}") from error
            result.update({(path.relative_to(root).as_posix(), name): count
                           for name, count in names.items()})
    return result


def validate(root: Path, records: list) -> int:
    if not isinstance(records, list):
        raise ValueError("ownership records must be a list")
    covered = Counter()
    for record in records:
        required = {"path", "names", "class", "scope", "contract"}
        if (not isinstance(record, dict) or not required <= set(record)
                or set(record) - required - {"occurrences"}):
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
        occurrences = record.get("occurrences", {})
        if (not isinstance(occurrences, dict) or set(occurrences) - set(names)
                or any(type(n) is not int or n < 2 for n in occurrences.values())):
            raise ValueError("invalid repeated static occurrence counts")
        for name in names:
            if not isinstance(name, str) or not name.isidentifier():
                raise ValueError("invalid static name")
            key = (path, name)
            if key in covered:
                raise ValueError(f"duplicate ownership record: {key}")
            covered[key] = occurrences.get(name, 1)
    actual = inventory(root)
    if covered != actual:
        raise ValueError(f"ownership drift: missing={sorted(actual - covered)}, "
                         f"stale={sorted(covered - actual)}")
    return actual.total()


def main() -> int:
    try:
        records = json.loads((ROOT / "docs/kernel-ownership.json").read_text())
        count = validate(ROOT, records)
    except (OSError, ValueError, TypeError) as error:
        print(f"Kernel ownership rejected: {error}")
        return 1
    print(f"Kernel ownership records match {count} initialized static declarations (including aliases/tests).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
