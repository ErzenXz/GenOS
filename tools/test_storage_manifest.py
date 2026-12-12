#!/usr/bin/env python3
"""Exercise actual offline manifest CLI using independently constructed fixtures.

No VM, normal volume, or retained binary artifact is needed. Synthetic growth
manifests test preflight bounds, not a nonexistent new-provider importer.
"""
from __future__ import annotations

import hashlib
import os
from pathlib import Path
import subprocess
import tempfile

from test_scripting import disk_fixture


def encode(entries: list[tuple[str, int, str, str]]) -> bytes:
    body = ("GENOS-NAMESPACE 1\npolicy=ascii-ci-v1\nmetadata=absent\nfeatures=0\n"
            + str(len(entries)) + "\n"
            + "".join(f"{kind} {length} {digest} {path}\n" for kind, length, digest, path in entries))
    checksum = 0xcbf29ce484222325
    for byte in body.encode():
        checksum = ((checksum ^ byte) * 0x100000001b3) & ((1 << 64) - 1)
    return (body + f"{checksum:016x}\n").encode()


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    cli = root / "target/debug/xtask"
    with tempfile.TemporaryDirectory(prefix="genos-manifest-cli-") as temporary:
        directory = Path(temporary)
        source = directory / "source.img"
        manifest = directory / "namespace"
        files = {"Mixed": None, "Mixed/Binary": bytes([0, 255, 10, 13]) * 2048, "Empty": b""}
        initial = disk_fixture(files)
        source.write_bytes(initial)

        def command(*args, success=True, contains=""):
            result = subprocess.run([str(cli), *map(str, args)], cwd=root, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30)
            if (result.returncode == 0) != success or contains not in result.stdout:
                raise ValueError(f"unexpected CLI result: {args!r}\n{result.stdout}")
            return result.stdout

        command("manifest-data", source, manifest)
        if os.name == "posix" and manifest.stat().st_mode & 0o777 != 0o600:
            raise ValueError("published manifest permissions differ from 0600")
        expected = encode([("D" if data is None else "F", len(data or b""),
                            "-" if data is None else hashlib.sha256(data).hexdigest(),
                            "/USER/" + name) for name, data in files.items()])
        if manifest.read_bytes() != expected:
            raise ValueError("manifest differs from independently encoded path/kind/length/hash/order")
        command("verify-data-manifest", source, manifest, contains="matches recovered")
        command("check-gfs2-downgrade", manifest, contains="no conversion or activation")
        command("manifest-data", source, manifest, success=False)  # Never replace.
        command("manifest-data", source, source, success=False)  # Source alias.
        if manifest.read_bytes() != expected or source.read_bytes() != initial:
            raise ValueError("export changed an existing owner/source")
        source.write_bytes(disk_fixture({**files, "Extra": b"unexported"}))
        command("verify-data-manifest", source, manifest, success=False, contains="differs")
        source.write_bytes(initial)
        damaged = directory / "damaged"
        damaged.write_bytes(expected[:-1])
        command("verify-data-manifest", source, damaged, success=False)
        command("check-gfs2-downgrade", damaged, success=False)
        growth = [("F", 8193, "a" * 64, "/USER/" + str(n) + "X" * 59) for n in range(32)]
        over = directory / "growth"
        over.write_bytes(encode(growth))
        report = command("check-gfs2-downgrade", over, success=False, contains="downgrade refused")
        for _, _, _, path in growth:
            for reason in ("path exceeds 64 bytes", "file exceeds 8192 bytes"):
                if f"{path}: {reason}" not in report:
                    raise ValueError("preflight omitted an unrepresentable entry/reason")
        for _, _, _, path in growth[30:]:
            if f"{path}: exceeds 30 persistent entries" not in report:
                raise ValueError("preflight omitted namespace exhaustion")
        command("manifest-data", source, success=False, contains="usage:")
        command("verify-data-manifest", source, manifest, "extra", success=False, contains="usage:")
        command("check-gfs2-downgrade", manifest, "extra", success=False, contains="usage:")
        if over.read_bytes() != encode(growth) or source.read_bytes() != initial:
            raise ValueError("preflight changed manifest/source")
        if any(path.name.startswith(".genos-") for path in directory.iterdir()):
            raise ValueError("ordinary CLI failure leaked a temporary file")
    print("STORAGE_MANIFEST_CLI_OK exact independent manifest; binary/empty/directory data; "
          "verification/refusal; 32 oversized entries with every reason; source preservation/cleanup")


if __name__ == "__main__":
    main()
