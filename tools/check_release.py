#!/usr/bin/env python3
"""Source consistency checks for the experimental console package."""
from pathlib import Path
import re
import sys
import tomllib

from reference_vm import load_profile
from release_inventory import check_inventory, write_inventory
from test_console_workflow import quotas

ROOT = Path(__file__).resolve().parents[1]
FIELDS = {
    "crates/abi/src/lib.rs": "BOOT_INFO_VERSION USER_ABI_VERSION USER_IMAGE_LAYOUT_VERSION USER_SYSCALL_ABI_VERSION USER_CONSOLE_TEXT_MAX USER_PATH_MAX USER_FILE_READ_MAX USER_FILE_WRITE_MAX",
    "kernel/src/vfs.rs": "MAX_FILE_BYTES MAX_USER_BYTES LARGE_USER_BYTES",
    "kernel/src/session_volume.rs": "ENTRIES FILE_BYTES BLOCKS BLOCK",
    "kernel/src/storage_format.rs": "RECORD_VERSION LARGE_VERSION SLOT_SECTORS SECTOR_BYTES DATA_PAGE PARTITION_TYPE_GENOS PARTITION_TYPE_GENOS_READ_ONLY",
    "userspace/shell/src/parser.rs": "INPUT_CAPACITY WORD_CAPACITY",
    "tools/xtask/src/main.rs": "DATA_IMAGE_BYTES",
}


def profile_table(root):
    vm = load_profile(root)
    compiler = tomllib.loads((root / "rust-toolchain.toml").read_text())["toolchain"]
    if compiler["channel"] != vm["rust_release"]:
        raise ValueError("toolchain differs from the reference compiler")
    rows = ["| Source | Setting | Value |", "| --- | --- | --- |"]
    for key, value in sorted(vm.items()):
        if not key.startswith("network_"):
            rows.append(f"| reference-vm.conf | `{key}` | `{value}` |")
    workflow = (root / "tools/test_console_workflow.py").read_text()
    if workflow.count('"-net", "none"') != 1 or '"-netdev"' in workflow:
        raise ValueError("review offline console launch arguments")
    for item in quotas(root).values():
        rows.append(f"| {item['source']} | `{item['constant']}` | `{item['value']}` |")
    for path, names in FIELDS.items():
        source = (root / path).read_text()
        for name in names.split():
            values = re.findall(rf"^(?:pub )?const {name}: \w+ = ([^;\n]+);$", source, re.M)
            if len(values) != 1:
                raise ValueError(f"missing or ambiguous {path} {name}")
            rows.append(f"| {path} | `{name}` | `{values[0]}` |")
    return "\n".join(rows)


def check_profile(root):
    doc = (root / "docs/CONSOLE_RELEASE.md").read_text()
    if doc.split("<!-- release table -->")[1:] != ["\n" + profile_table(root) + "\n", "\n"]:
        raise ValueError("stale release table, compare with tools/check_release.py --table")


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--table"]:
            print(profile_table(ROOT))
        elif sys.argv[1:] == ["--write-inventory"]:
            write_inventory(ROOT)
        elif not sys.argv[1:] or sys.argv[1:] == ["--check"]:
            check_inventory(ROOT)
            check_profile(ROOT)
            print("Console profile and dependency inventory match source settings")
        else:
            sys.exit("usage: check_release.py [--check | --table | --write-inventory]")
    except (OSError, KeyError, ValueError, TypeError) as error:
        sys.exit(str(error))
