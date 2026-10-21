#!/usr/bin/env python3
"""Enforce kernel presentation and typed-handle dependency directions."""

from pathlib import Path
import re


ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "kernel/src"
COMPOSITION = {"main.rs", "lib.rs", "shell.rs"}
PRESENTATION = re.compile(r"\b(?:display|shell)\s*::|::\s*(?:display|shell)\b|\bDisplayManager\b")
AUTHORITY = re.compile(
    r"\b(?:runtime|storage|userspace|process_handle|file_handle|network|network_device|paging|memory|ramfs|socket)\s*::"
    r"|::\s*(?:runtime|storage|userspace|process_handle|file_handle|network|network_device|paging|memory|ramfs|socket)\b"
)
MUTABLE_AUTHORITY = re.compile(
    r"&\s*mut\s+(?:RamVfs|TaskRegistry|ProcessManager|RuntimeCoordinator|PersistentFs|SocketSet|ProcessHandles|FileHandles|GenerationSequence|UserProcess|ManagedProcess)\b"
)

# This leaf module may use the shared capability registry and ABI constants, but
# process actions, mapping, scheduling and I/O remain with their coordinators.
# Deliberately conservative word matching also catches grouped/aliased imports.
PROCESS_HANDLE_COORDINATION = re.compile(
    r"\b(?:userspace|runtime|paging|memory|physmem|network|network_device|storage"
    r"|scheduler|syscall|native_image|cpu_context|user_copy|vfs|ramfs|socket|endpoint"
    r"|ProcessManager|AddressSpace|UserProcess|RuntimeCoordinator)\b"
)


# Private construction may map and destroy roots but cannot publish coordinator
# slots, authority registries, runtime work or transport operations.
IMAGE_COORDINATION = re.compile(
    r"\b(?:ProcessManager|ManagedProcess|HandleTable|ProcessHandles|FileHandles|SocketSet|RamVfs"
    r"|runtime|network|storage|scheduler)\b|use\s+super\s*::\s*\*"
)
COPY_COORDINATION = re.compile(
    r"\b(?:ProcessManager|ManagedProcess|UserProcess|HandleTable|ProcessHandles|FileHandles"
    r"|AddressSpace|RamVfs|runtime|network|storage|scheduler)\b"
)


def violations(path: Path, source: str) -> list[str]:
    """Return forbidden source lines; Rust's type checker enforces read-only borrows."""
    relative = path.as_posix()
    if relative.startswith("kernel/src/display/"):
        forbidden = (AUTHORITY, MUTABLE_AUTHORITY)
    elif relative == "kernel/src/userspace_image.rs":
        forbidden = (PRESENTATION, IMAGE_COORDINATION)
    elif relative == "kernel/src/userspace_copy.rs":
        forbidden = (PRESENTATION, COPY_COORDINATION)
    elif relative in {"kernel/src/process_handle.rs", "kernel/src/file_handle.rs"}:
        forbidden = (PRESENTATION, PROCESS_HANDLE_COORDINATION)
    elif relative.startswith("kernel/src/") and path.name not in COMPOSITION:
        forbidden = (PRESENTATION,)
    else:
        return []
    return [
        f"{relative}:{number}: {line.strip()}"
        for number, line in enumerate(source.splitlines(), 1)
        if any(pattern.search(line) for pattern in forbidden)
    ]


def scan() -> list[str]:
    found = []
    for path in sorted(SOURCE.rglob("*.rs")):
        relative = path.relative_to(ROOT)
        found.extend(violations(relative, path.read_text()))
    return found


if __name__ == "__main__":
    errors = scan()
    if errors:
        for error in errors:
            print(error)
        raise SystemExit("kernel dependency direction violation")
    print("Kernel dependency directions passed")
