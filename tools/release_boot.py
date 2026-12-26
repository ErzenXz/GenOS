"""Verify actual FAT payload restoration after failed and successful memory validation."""
from hashlib import sha256
import os
from pathlib import Path
import subprocess

from test_exception_entry import require_clean_source

ROOT = Path(__file__).resolve().parents[1]
FILES = {
    "::/EFI/BOOT/BOOTX64.EFI": "target/x86_64-unknown-uefi/debug/bootloader.efi",
    "::/EFI/GENOS/KERNEL.ELF": "target/x86_64-unknown-none/debug/kernel",
    "::/EFI/GENOS/INITRD.GRD": "build/INITRD.GRD",
}
MODE = ["Normal", FILES["::/EFI/GENOS/KERNEL.ELF"], FILES["::/EFI/BOOT/BOOTX64.EFI"]]
RESTORED = "production kernel excludes network fault-injection hooks"
FAILURE = "GENOS_OVMF_CODE must name a readable x86_64 OVMF/EDK2 firmware file"


def normal_payloads(root):
    if (root / "build/image-mode.txt").read_text().splitlines() != MODE:
        raise ValueError("wrong restored build mode")
    result = {}
    for name, source in FILES.items():
        payload = subprocess.check_output(
            ["mcopy", "-i", "build/genos.img", name, "-"], cwd=root, timeout=30)
        if not payload or payload != (root / source).read_bytes():
            raise ValueError(f"wrong image payload {name}")
        result[name] = sha256(payload).hexdigest()
    return result


def verify_restore(root, baseline, *, inject):
    directory = root / "build/validation-evidence"
    before = set(directory.glob("*/serial-memory/manifest.txt"))
    env = os.environ.copy()
    if inject:
        # A directory cannot be admitted as firmware. Fail after image packaging.
        env["GENOS_OVMF_CODE"] = str(root)
    result = subprocess.run(["cargo", "xtask", "test-memory"], cwd=root, env=env,
                            stdout=subprocess.PIPE, text=True)
    print(result.stdout, end="", flush=True)
    restored = normal_payloads(root)
    if restored != baseline:
        raise ValueError("normal payloads changed during restoration")
    fresh = set(directory.glob("*/serial-memory/manifest.txt")) - before
    if len(fresh) != 1:
        raise ValueError("missing or ambiguous validation attempt")
    path = fresh.pop()
    lines = path.read_text().splitlines()
    status = "failed" if inject else "passed"
    expected_failure = f'failure=Some("{FAILURE}")' if inject else "failure=None"
    if (result.returncode != int(inject) or result.stdout.splitlines().count(RESTORED) != 1
            or [line for line in lines if line.startswith("status=")] != ["status=" + status]
            or [line for line in lines if line.startswith("failure=")] != [expected_failure]):
        raise ValueError(f"unexpected validation outcome at {path}")
    print(f"{path}: {status}, restored {restored}", flush=True)


def main():
    commit = require_clean_source(ROOT)
    for command in ("reference-check", "build"):
        subprocess.run(["cargo", "xtask", command], cwd=ROOT, check=True)
    baseline = normal_payloads(ROOT)
    print(f"{commit}: normal {baseline}", flush=True)
    for inject in (True, False):
        verify_restore(ROOT, baseline, inject=inject)
    # Rebuild and run the standard interactive debug/release boundaries.
    subprocess.run(["cargo", "xtask", "test-reference"], cwd=ROOT, check=True)
    if require_clean_source(ROOT) != commit:
        raise ValueError("source changed during restoration probe")


if __name__ == "__main__":
    main()
