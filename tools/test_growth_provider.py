#!/usr/bin/env python3
"""Verify pinned C inputs, sanitized host boundary and freestanding objects.

Uses only the installed compiler and Python standard library; never downloads.
All objects, sanitizer binaries and compiler stack reports live in a temp dir.
"""

import hashlib
import os
from pathlib import Path
import re
import struct
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "kernel/growth"
LOCK = {
    "lfs.c": "a36d6a095785ddea9571d541d68d3e4ef01d5b255a99d17d3f07fb6ea60ea132",
    "lfs.h": "b1befd7288d08815accc8f9af744c55686c0b9e3ac0061c32ceee38a1b3eb96d",
    "lfs_util.c": "f2fbde533670560434bd9f5a547174cc7c5a4670a02c47b4bd85180dced8b2ec",
    "lfs_util.h": "548d46aa524dc7449e16739286c1a422a52f9de727ff0be0c2ffc5593f5ca981",
    "LICENSE.md": "0cb4ff1daf5fdc1359c6a6ee3116092f08fc100c9d58b1b77ab17bfd801f856d",
}


def object_symbols(path):
    """Inspect our compiler's ELF64 output without another tool dependency."""
    blob = path.read_bytes()
    assert blob[:6] == b"\x7fELF\x02\x01", "expected little-endian ELF64"
    assert struct.unpack_from("<H", blob, 18)[0] == 62, "expected x86_64"
    offset = struct.unpack_from("<Q", blob, 40)[0]
    entry_size, count = struct.unpack_from("<HH", blob, 58)
    assert entry_size == 64
    sections = [struct.unpack_from("<IIQQQQIIQQ", blob, offset + i * entry_size)
                for i in range(count)]
    defined, undefined = set(), set()
    text_bytes = sum(s[5] for s in sections if s[2] & 4)
    for section in sections:
        if section[1] != 2:
            continue
        strings = sections[section[6]]
        names = blob[strings[4]:strings[4] + strings[5]]
        assert section[9] == 24
        for position in range(section[4], section[4] + section[5], 24):
            name, info, _, index, _, _ = struct.unpack_from("<IBBHQQ", blob, position)
            if not name or not info >> 4:
                continue
            value = names[name:names.index(b"\0", name)].decode()
            (defined if index else undefined).add(value)
    return defined, undefined, text_bytes


def main():
    for name, expected in LOCK.items():
        assert hashlib.sha256((SOURCE / name).read_bytes()).hexdigest() == expected, name
    print("GROWTH_SOURCE_PIN_OK commit=6cb4e86540eca0d9ba62500a298385c9d863c8be files=5", flush=True)
    compiler = os.environ.get("GENOS_GROWTH_CC", "clang")
    subprocess.run([compiler, "--version"], check=True)
    flags = [compiler, "-std=c11", "-O2", "-ffreestanding", "-fno-builtin",
             "-fno-stack-protector", "-Wall", "-Wextra", "-Werror", "-Wvla",
             "-DLFS_CONFIG=growth_config.h", "-I", str(SOURCE)]
    with tempfile.TemporaryDirectory(prefix="genos-growth-") as temporary:
        temporary = Path(temporary)
        program = temporary / "boundary"
        files = [str(SOURCE / (name + ".c")) for name in ("lfs", "lfs_util", "growth")]
        subprocess.run(flags + ["-fsanitize=address,undefined", "-fno-omit-frame-pointer"]
                       + files + [str(SOURCE / "smoke.c"), "-o", str(program)], check=True)
        environment = dict(os.environ, UBSAN_OPTIONS="halt_on_error=1", ASAN_OPTIONS="halt_on_error=1")
        subprocess.run([str(program)], env=environment, check=True)
        print("GROWTH_C_BOUNDARY_OK sanitizers=address,undefined bytes=1048576 slots=16 disposal_io=0", flush=True)
        defined, undefined, text_bytes, frames = set(), set(), 0, []
        for name, source in zip(("lfs", "lfs_util", "growth"), files):
            output = temporary / (name + ".o")
            bare_metal = flags + ["--target=x86_64-unknown-none-elf", "-mno-red-zone",
                                  "-mcmodel=large", "-fno-pic", "-mgeneral-regs-only",
                                  "-msoft-float", "-mno-sse", "-mno-sse2", "-mno-mmx"]
            subprocess.run(bare_metal + ["-fstack-usage", "-c", source, "-o", str(output)], check=True)
            assembly = temporary / (name + ".s")
            subprocess.run(bare_metal + ["-S", source, "-o", str(assembly)], check=True)
            text = assembly.read_text()
            assert not re.search(r"%(?:[xyz]mm\d+|mm[0-7]|st(?:\([0-7]\))?)\b", text), "kernel SIMD/x87 register"
            assert not re.search(r"^\s*(?:f[a-z0-9]+|vzero[a-z]+)\s", text, re.M), "kernel floating-point instruction"
            found, needed, size = object_symbols(output)
            defined.update(found)
            undefined.update(needed)
            text_bytes += size
            report = output.with_suffix(".su")
            # With custom inline utilities, lfs_util.c has no emitted functions.
            # Clang omits its empty report; nonempty text must have a report.
            if not report.exists():
                assert size == 0 and not found and not needed, "missing C stack report"
                continue
            for line in report.read_text().splitlines():
                function, frame, kind = line.split("\t")
                assert kind == "static", "unexpected dynamic C stack: " + line
                frames.append((int(frame), function))
        assert not undefined - defined, "hosted/unresolved symbols: " + repr(undefined - defined)
        maximum, function = max(frames)
        print(f"GROWTH_FREESTANDING_OK target=x86_64-unknown-none-elf text_bytes={text_bytes} "
              f"unresolved=0 "
              f"simd_x87_assembly=absent maximum_static_frame={maximum} function={function}")
        print("Static per-function frames are compiler reports, not measured call-chain high-water.")


if __name__ == "__main__":
    main()
