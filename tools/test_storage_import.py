#!/usr/bin/env python3
"""Exercise the real offline cross-format importer on disposable GFS2 images.

Requires the feature-enabled xtask binary. No VM or retained image is used;
same-provider target verification is not an independent littlefs decoder.
"""
from __future__ import annotations

import os
from pathlib import Path
import struct
import subprocess
import tempfile

from test_scripting import disk_fixture


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    cli = root / "target/debug/xtask"
    with tempfile.TemporaryDirectory(prefix="genos-import-cli-") as temporary:
        directory = Path(temporary)
        source = directory / "source.img"
        target = directory / "candidate.img"
        files = {"Mixed": None, "Mixed/Nested": None,
                 "Mixed/Nested/Binary.bin": bytes(range(256)) * 2,
                 "Mixed/Empty": b"", "EmptyDir": None}
        initial = disk_fixture(files)
        source.write_bytes(initial)

        def command(*args, success=True, contains=""):
            result = subprocess.run([str(cli), *map(str, args)], cwd=root, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120)
            if (result.returncode == 0) != success or contains not in result.stdout:
                raise ValueError(f"unexpected CLI result: {args!r}\n{result.stdout}")
            return result.stdout

        def unchanged():
            if source.read_bytes() != initial or target.read_bytes() != imported:
                raise ValueError("command changed the retained source or published candidate")
            if any(path.name.startswith(".genos-") for path in directory.iterdir()):
                raise ValueError("ordinary CLI failure leaked a temporary file")

        command("migrate-data", source, target)
        imported = target.read_bytes()
        if imported == initial:
            raise ValueError("migration returned the unchanged legacy image")
        if os.name == "posix" and target.stat().st_mode & 0o777 != 0o600:
            raise ValueError("published candidate permissions differ from 0600")
        command("verify-migrated-data", source, target)
        legacy = directory / "converted.img"
        command("downgrade-data", source, target, legacy)
        command("downgrade-data", source, target, legacy, success=False)
        expected = bytearray(initial)
        expected[450] = 0x7e
        expected[105 * 512:145 * 512] = expected[65 * 512:105 * 512]
        if legacy.read_bytes() != expected:
            raise ValueError("downgrade differs from independently encoded v3 slots")
        unchanged()
        command("migrate-data", source, target, success=False)
        command("migrate-data", source, source, success=False)
        owner = directory / "owned"
        owner.write_bytes(b"existing owner")
        command("migrate-data", source, owner, success=False)
        if owner.read_bytes() != b"existing owner":
            raise ValueError("importer replaced another owner's destination")
        if os.name == "posix":
            alias = directory / "source-alias"
            os.link(source, alias)
            command("migrate-data", source, alias, success=False)
            link = directory / "destination-link"
            link.symlink_to(source)
            command("migrate-data", source, link, success=False)
            if not link.is_symlink():
                raise ValueError("importer replaced a destination symlink")
        unchanged()

        # Independently generated source changes must fail full namespace
        # verification, including kind, spelling, length and binary payload.
        for changed in [
            {**files, "Extra": b"extra"},
            {**files, "Mixed/Nested/Binary.bin": b"different"},
            {**files, "Mixed/Empty": None},
            {name.replace("Binary.bin", "binary.bin"): data for name, data in files.items()},
        ]:
            other = directory / "other.img"
            other.write_bytes(disk_fixture(changed))
            command("verify-migrated-data", other, target, success=False)
            unchanged()

        # Target format/magic, sector truncation and wholly corrupt media are
        # refused without relying on an importer-private envelope offset.
        for index, damaged in enumerate([
            b"", imported[:16], imported[:-1], bytes(len(imported)),
            bytes([imported[0] ^ 0xff]) + imported[1:],
        ]):
            bad = directory / f"bad-target-{index}"
            bad.write_bytes(damaged)
            command("verify-migrated-data", source, bad, success=False)
            if bad.read_bytes() != damaged:
                raise ValueError("verification modified corrupt input")
            unchanged()

        # Legacy version, namespace and capacity failures happen before any
        # destination becomes visible. These fixtures use the independent GFS2
        # encoder rather than asking the importer to generate its own inputs.
        unknown_version = bytearray(initial)
        unknown_version[65 * 512 + 4:65 * 512 + 6] = b"\xff\xff"
        # Keep the independent fixture checksum valid so this is specifically
        # an unsupported-version input rather than incidental corruption.
        slot = memoryview(unknown_version)[65 * 512:105 * 512]
        struct.pack_into("<I", slot, 20, 0)
        checksum = 0x811c9dc5
        for byte in slot:
            checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
        struct.pack_into("<I", slot, 20, checksum)
        # The ordinary fixture encoder enforces the 30-entry limit. Append an
        # actual 31st entry and re-sign the slot to exercise the CLI decoder.
        excess = bytearray(disk_fixture({f"F{n}": b"" for n in range(30)}))
        record = memoryview(excess)[65 * 512:105 * 512]
        end = struct.unpack_from("<I", record, 16)[0]
        entry = struct.pack("<BBH", 9, 1, 0) + b"/USER/F30"
        record[end:end + len(entry)] = entry
        record[6] = 31
        struct.pack_into("<II", record, 16, end + len(entry), 0)
        checksum = 0x811c9dc5
        for byte in record:
            checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
        struct.pack_into("<I", record, 20, checksum)
        invalid_sources = [b"", bytes(unknown_version),
                           disk_fixture({"A": b"one", "a": b"two"}),
                           disk_fixture({"Missing/Child": b"no parent"}),
                           bytes(excess)]
        for index, damaged in enumerate(invalid_sources):
            bad = directory / f"bad-source-{index}"
            destination = directory / f"refused-{index}"
            bad.write_bytes(damaged)
            command("migrate-data", bad, destination, success=False)
            if destination.exists() or bad.read_bytes() != damaged:
                raise ValueError("refused import published output or changed its source")
            unchanged()
        command("migrate-data", source, success=False, contains="usage:")
        command("verify-migrated-data", source, target, "extra", success=False, contains="usage:")
        unchanged()
    print("STORAGE_IMPORT_CLI_OK binary/empty/nested directory roundtrip; exact namespace "
          "verification; overwrite/alias/corruption/version/capacity refusal; source preservation/cleanup")


if __name__ == "__main__":
    main()
