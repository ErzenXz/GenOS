#!/usr/bin/env python3
"""Reject malformed boot handoffs before allocator/architecture initialization.

Fixtures modify the loader input, never the production validator. Source,
patches, image, serial output and failure manifests are retained per case.
"""
from __future__ import annotations

import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import time

from test_exception_entry import firmware_path, replace_once, require_clean_source
from reference_vm import environment, load_profile, qemu_args

LOADER_ERRORS = {
    "loader-stride": "DescriptorStride",
    "loader-length": "DescriptorLength",
    "loader-empty": "Empty",
    "loader-capacity": "Capacity",
    "loader-range": "Range",
    "loader-alignment": "Alignment",
    "loader-overlap": "Overlap",
}
LOADER_CASES = ("loader-version", *LOADER_ERRORS)
CASES = (*LOADER_CASES, "count", "overlap", "initrd-usable", "kernel-usable", "cmdline",
         "initrd-info-alias", "initrd-kernel-alias", "framebuffer-kernel-alias",
         "framebuffer-unmapped", "initrd-slice-overflow", "allocation-0", "allocation-1", "allocation-2",
         "firmware-grow", "firmware-stale", "firmware-grow-stale",
         "firmware-capacity", "firmware-stale-exhaustion")


SUCCESS_CASES = ("firmware-grow", "firmware-stale", "firmware-grow-stale")


def completion_marker(case: str) -> str:
    if case in SUCCESS_CASES:
        return "NORMAL_SHELL_READY"
    if case.startswith("allocation-"):
        return "BOOT_ALLOCATION_REJECTED reclaimed=true"
    if case.startswith("firmware-"):
        return "BOOT_FIRMWARE_EXIT_REJECTED"
    return "BOOT_MEMORY_MAP_REJECTED" if case in LOADER_CASES else "BOOT_INFO_REJECTED"


def loader_error_record(case: str) -> str:
    return f"BOOT_MEMORY_FIXTURE_ERROR case={case} error={LOADER_ERRORS[case]}"


def patch_fixture(root: Path, case: str) -> str:
    relative = ("bootloader/src/pages.rs" if case.startswith("allocation-") else
                "bootloader/src/firmware.rs" if case.startswith("firmware-") else
                "bootloader/src/main.rs")
    path = root / relative
    before = path.read_text()
    if case.startswith("allocation-") and case in CASES:
        after = replace_once(before, "const FAIL_ALLOCATION: Option<usize> = None;",
                             f"const FAIL_ALLOCATION: Option<usize> = Some({case[-1]});")
    elif case.startswith("firmware-") and case in CASES:
        after = before
        if case == "firmware-capacity":
            after = replace_once(after, "        let mut meta = Meta {", """
        if !buffer.is_empty() {
            crate::serial_record(b"BOOT_FIXTURE_MAP_CAPACITY\\r\\n");
            return Err(CallError::BufferTooSmall(firmware_exit::MAP_BYTES + 1));
        }
        let mut meta = Meta {""")
        if case in ("firmware-grow", "firmware-grow-stale"):
            after = replace_once(after, "        let mut meta = Meta {", """
        static READS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
        if READS.fetch_add(1, core::sync::atomic::Ordering::Relaxed) == 0 {
            crate::serial_record(b"BOOT_FIXTURE_MAP_GROWTH\\r\\n");
            return Err(CallError::BufferTooSmall(5000));
        }
        let mut meta = Meta {""")
        if case == "firmware-grow-stale":
            after = replace_once(after, "impl Firmware for Services {", """
static GROW_AFTER_STALE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
impl Firmware for Services {""")
            after = replace_once(after, "        let mut meta = Meta {", """
        if GROW_AFTER_STALE.swap(false, core::sync::atomic::Ordering::Relaxed) {
            crate::serial_record(b"BOOT_FIXTURE_MAP_REGROWTH\\r\\n");
            return Err(CallError::BufferTooSmall(buffer.len() + 1000));
        }
        let mut meta = Meta {""")
        if case in ("firmware-stale", "firmware-grow-stale", "firmware-stale-exhaustion"):
            condition = "attempt < firmware_exit::EXIT_LIMIT" if case == "firmware-stale-exhaustion" else "attempt == 0"
            after = replace_once(after, "        let status = unsafe { (self.exit)(self.image, key) };", f"""
        static EXITS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
        let attempt = EXITS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        let injected = {condition};
        let submitted = if injected {{ key.wrapping_sub(1) }} else {{ key }};
        let status = unsafe {{ (self.exit)(self.image, submitted) }};
        if injected {{
            assert_eq!(status, Status::INVALID_PARAMETER);
            crate::serial_record(b"BOOT_FIXTURE_STALE_REJECTED\\r\\n");
        }} else if status == Status::SUCCESS {{
            crate::serial_record(b"BOOT_FIXTURE_EXIT_RETRIED\\r\\n");
        }}""")
        if case == "firmware-grow-stale":
            after = replace_once(after, "            assert_eq!(status, Status::INVALID_PARAMETER);",
                                 "            assert_eq!(status, Status::INVALID_PARAMETER);\n            GROW_AFTER_STALE.store(true, core::sync::atomic::Ordering::Relaxed);")
        after = replace_once(after, "        } else if status == Status::SUCCESS {\n            Ok(meta)",
                             "        } else if status == Status::SUCCESS {\n            crate::serial_record(b\"BOOT_FIXTURE_MAP_REFRESHED\\r\\n\");\n            Ok(meta)")
    elif case == "loader-version":
        after = replace_once(before, "meta.desc_size, meta.desc_version", "meta.desc_size, 0xffff")
    elif case in LOADER_ERRORS:
        # Bounded stack-backed bytes replace only decoder inputs. No allocation,
        # firmware call or boot service can occur after ExitBootServices.
        length = {"loader-length": 39, "loader-empty": 0,
                  "loader-capacity": 40 * 257, "loader-overlap": 80}.get(case, 40)
        setup = f"    let mut fixture = [0u8; {length}];\n"
        if case in ("loader-range", "loader-alignment", "loader-overlap"):
            start = 1 if case == "loader-alignment" else 4096
            pages = "u64::MAX" if case == "loader-range" else "1u64"
            setup += (
                "    fixture[..4].copy_from_slice(&7u32.to_le_bytes());\n"
                f"    fixture[8..16].copy_from_slice(&{start}u64.to_le_bytes());\n"
                f"    fixture[24..32].copy_from_slice(&{pages}.to_le_bytes());\n"
            )
            if case == "loader-overlap":
                setup += "    let first = fixture[..40].try_into().unwrap();\n    let first: [u8; 40] = first;\n    fixture[40..].copy_from_slice(&first);\n"
        else:
            setup = setup.replace("let mut fixture", "let fixture")
        stride = 39 if case == "loader-stride" else 40
        expected = LOADER_ERRORS[case]
        anchor = "    boot_info.memory_map = boot_memory::decode_uefi_map(bytes, meta.desc_size, meta.desc_version)?;"
        replacement = (
            "    let _ = bytes;\n" + setup +
            f"    let result = boot_memory::decode_uefi_map(&fixture, {stride}, 1);\n"
            f"    if result.as_ref().err() != Some(&boot_memory::BootMemoryError::{expected}) {{\n"
            "        halt_after_exit(b\"BOOT_MEMORY_FIXTURE_WRONG_ERROR\\r\\n\");\n"
            "    }\n    boot_info.memory_map = result?;"
        )
        after = replace_once(before, anchor, replacement)
        rejection = 'halt_after_exit(b"BOOT_MEMORY_MAP_REJECTED\\r\\n");'
        tagged = f'halt_after_exit(b"{loader_error_record(case)}\\r\\nBOOT_MEMORY_MAP_REJECTED\\r\\n");'
        after = replace_once(after, rejection, tagged)
    else:
        mutations = {
            "count": "boot_info.memory_map.region_count = 257;",
            "overlap": "boot_info.memory_map.regions[1] = boot_info.memory_map.regions[0];",
            "initrd-usable": "boot_info.initrd.base = boot_info.memory_map.regions.iter().find(|r| r.kind == genos_abi::MemoryRegionKind::Usable).unwrap().start; boot_info.initrd.size = 4096;",
            "kernel-usable": "for r in &mut boot_info.memory_map.regions { if r.start <= kernel_entry && kernel_entry < r.start.saturating_add(r.size) { r.kind = genos_abi::MemoryRegionKind::Usable; } }",
            "cmdline": "boot_info.cmdline_len = 129;",
            "initrd-slice-overflow": "assert!((boot_info_ptr as u64) < 0x100000000 && kernel_entry < 0x100000000); boot_info.memory_map.region_count = 2; boot_info.memory_map.regions[0] = genos_abi::MemoryRegion { start: 0, size: 0x100000000, kind: genos_abi::MemoryRegionKind::Bootloader }; boot_info.memory_map.regions[1] = genos_abi::MemoryRegion { start: 0x100000000, size: 1u64 << 63, kind: genos_abi::MemoryRegionKind::Bootloader }; boot_info.initrd.base = 0x100000000; boot_info.initrd.size = 1u64 << 63;",
            "initrd-info-alias": "boot_info.initrd.base = boot_info_ptr as u64; boot_info.initrd.size = 1;",
            "initrd-kernel-alias": "boot_info.initrd.base = kernel_entry; boot_info.initrd.size = 1;",
            "framebuffer-kernel-alias": "boot_info.framebuffer = genos_abi::FramebufferInfo { base: kernel_entry, size: 4096, width: 8, height: 8, stride: 8, pixel_format: genos_abi::PixelFormat::Bgr };",
            "framebuffer-unmapped": "assert!(boot_info.memory_map.regions[..boot_info.memory_map.region_count as usize].iter().all(|r| r.start >= 0x4000001000 || r.start.saturating_add(r.size) <= 0x4000000000)); boot_info.framebuffer = genos_abi::FramebufferInfo { base: 0x4000000000, size: 4096, width: 8, height: 8, stride: 8, pixel_format: genos_abi::PixelFormat::Bgr };",
        }
        if case not in mutations:
            raise ValueError(f"unknown boot memory case: {case}")
        anchor = "    // SAFETY: boot_info_ptr is a retained, aligned page allocation;"
        after = replace_once(before, anchor, f"    {mutations[case]}\n\n" + anchor)
    path.write_text(after)
    return "".join(difflib.unified_diff(before.splitlines(True), after.splitlines(True),
        fromfile=f"a/{relative}", tofile=f"b/{relative}"))


def validate_log(log: str, case: str) -> None:
    lines = log.replace("\r", "").splitlines()
    marker = completion_marker(case)
    if lines.count(marker) != 1:
        raise ValueError("missing or duplicated exact completion marker")
    records = [line for line in lines if "BOOT_MEMORY_FIXTURE_ERROR" in line]
    expected = [loader_error_record(case)] if case in LOADER_ERRORS else []
    if records != expected or (expected and lines.index(expected[0]) >= lines.index(marker)):
        raise ValueError("missing, duplicated, wrong-case or reordered decoder error")
    if case not in CASES or any(token in log for token in ("BOOT_MEMORY_FIXTURE_WRONG_ERROR", "BOOT_MEMORY_FIXTURE_INPUT_REJECTED")):
        raise ValueError("unknown or rejected boot fixture")
    successful = case in SUCCESS_CASES
    enters_kernel = successful or (not case.startswith(("allocation-", "firmware-"))
                                   and case not in LOADER_CASES)
    if lines.count("GenOS kernel entered") != int(enters_kernel):
        raise ValueError("wrong rejection phase")
    forbidden = ["EXCEPTION_FRAME", "KERNEL PANIC", "BOOTLOADER_PANIC",
                 "BOOT_ALLOCATION_REJECTED reclaimed=false"]
    if successful:
        for required in ("BOOT_MEMORY_MAP_VALIDATED", "GENOS_READY"):
            if lines.count(required) != 1:
                raise ValueError(f"missing or duplicated successful boot boundary: {required}")
        if not (lines.index("GenOS kernel entered") < lines.index("BOOT_MEMORY_MAP_VALIDATED")
                < lines.index("GENOS_READY") < lines.index("NORMAL_SHELL_READY")):
            raise ValueError("successful boot boundaries out of order")
        forbidden += ["BOOT_INFO_REJECTED", "BOOT_MEMORY_MAP_REJECTED",
                      "BOOT_FIRMWARE_EXIT_REJECTED", "BOOT_ALLOCATION_REJECTED"]
    else:
        forbidden += ["BOOT_MEMORY_MAP_VALIDATED", "FRAME_ALLOCATOR_BITMAP_READY",
                      "GDT/TSS initialized", "GENOS_READY", "NORMAL_SHELL_READY"]
        forbidden += [other for other in ("BOOT_INFO_REJECTED", "BOOT_MEMORY_MAP_REJECTED",
                      "BOOT_FIRMWARE_EXIT_REJECTED", "BOOT_ALLOCATION_REJECTED reclaimed=true")
                      if other != marker]
    for item in forbidden:
        if any(item in line for line in lines):
            raise ValueError(f"handoff continued or faulted: {item}")
    witnesses = {
        "BOOT_FIXTURE_MAP_GROWTH": int(case in ("firmware-grow", "firmware-grow-stale")),
        "BOOT_FIXTURE_MAP_REGROWTH": int(case == "firmware-grow-stale"),
        "BOOT_FIXTURE_MAP_CAPACITY": int(case == "firmware-capacity"),
        "BOOT_FIXTURE_STALE_REJECTED": (4 if case == "firmware-stale-exhaustion" else
                                        int(case in ("firmware-stale", "firmware-grow-stale"))),
        "BOOT_FIXTURE_EXIT_RETRIED": int(case in ("firmware-stale", "firmware-grow-stale")),
        "BOOT_FIXTURE_MAP_REFRESHED": (4 if case == "firmware-stale-exhaustion" else
                                       2 if case in ("firmware-stale", "firmware-grow-stale") else
                                       int(case == "firmware-grow")),
    }
    for witness, count in witnesses.items():
        if lines.count(witness) != count:
            raise ValueError(f"wrong fixture witness count: {witness}")
    if case == "firmware-grow-stale":
        if not (lines.index("BOOT_FIXTURE_MAP_GROWTH")
                < lines.index("BOOT_FIXTURE_MAP_REFRESHED")
                < lines.index("BOOT_FIXTURE_STALE_REJECTED")
                < lines.index("BOOT_FIXTURE_MAP_REGROWTH")
                < len(lines) - 1 - lines[::-1].index("BOOT_FIXTURE_MAP_REFRESHED")
                < lines.index("BOOT_FIXTURE_EXIT_RETRIED")):
            raise ValueError("growth/stale/regrowth witnesses out of order")
    # All injected firmware activity precedes kernel entry or terminal rejection.
    boundary = lines.index("GenOS kernel entered") if enters_kernel else lines.index(marker)
    for index, line in enumerate(lines):
        if line.startswith("BOOT_FIXTURE_") and index >= boundary:
            raise ValueError("fixture witness follows completion boundary")


def boot(root: Path, evidence: Path, case: str, timeout: int) -> None:
    # Keep this fault campaign explicit; the manifest retains exact arguments.
    log_path = evidence / "serial.log"
    args = qemu_args(root=root) + [
            "-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
            "-drive", load_profile(root)["boot_drive"] + ",file=build/genos.img", "-net", "none",
            "-display", "none", "-monitor", "none", "-serial", f"file:{log_path}", "-no-reboot"]
    (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
    marker = completion_marker(case)
    with (evidence / "qemu.log").open("w") as output:
        process = subprocess.Popen(args, cwd=root, stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                log = log_path.read_text(errors="replace") if log_path.exists() else ""
                if process.poll() is not None:
                    raise RuntimeError(f"QEMU exited unexpectedly: {process.returncode}")
                if marker in log:
                    time.sleep(0.5)
                    if process.poll() is not None:
                        raise RuntimeError("QEMU exited/reset after apparent rejection")
                    validate_log(log_path.read_text(errors="replace"), case)
                    return
                time.sleep(0.05)
            raise TimeoutError(f"no {marker} within {timeout}s")
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--case", choices=CASES)
    selection.add_argument("--loader-admission", action="store_true",
                           help="run every loader decoder case, retaining all failures")
    parser.add_argument("--timeout", type=int, default=120)
    options = parser.parse_args()
    if sys.version_info < (3, 12) or options.timeout <= 0:
        parser.error("Python >=3.12 and positive timeout required")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.run(["git", "archive", "--format=tar", commit], cwd=source,
                             stdout=subprocess.PIPE, check=True, timeout=30).stdout
    run = source / "build/boot-memory-evidence" / str(time.time_ns())
    cases = [options.case] if options.case else LOADER_CASES if options.loader_admission else CASES
    failures = []
    for case in cases:
        evidence = run / case
        evidence.mkdir(parents=True, exist_ok=False)
        manifest = {"case": case, "status": "incomplete", "commit": commit, "source_clean": True}
        try:
            firmware = Path(firmware_path())
            manifest.update(environment(firmware, source))
            with tempfile.TemporaryDirectory(prefix="genos-boot-memory-") as temporary:
                root = Path(temporary) / "source"
                root.mkdir()
                with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as source_archive:
                    source_archive.extractall(root, filter="data")
                fixture = patch_fixture(root, case)
                (evidence / "fixture.patch").write_text(fixture)
                manifest["fixture_sha256"] = hashlib.sha256(fixture.encode()).hexdigest()
                with (evidence / "build.log").open("w") as output:
                    subprocess.run(["cargo", "xtask", "build"], cwd=root, stdout=output,
                                   stderr=subprocess.STDOUT, check=True, timeout=600)
                manifest["image_sha256"] = hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest()
                boot(root, evidence, case, options.timeout)
                manifest["status"] = "passed"
        except Exception as error:
            manifest["status"] = "failed"
            manifest["failure"] = str(error)
            failures.append((case, str(error)))
        finally:
            serial = evidence / "serial.log"
            if serial.exists():
                manifest["serial_sha256"] = hashlib.sha256(serial.read_bytes()).hexdigest()
            (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        outcome = "OK" if manifest["status"] == "passed" else "FAILED"
        print(f"BOOT_MEMORY_PROBE_{outcome} case={case} evidence={evidence}", flush=True)
    if failures:
        raise RuntimeError(f"boot memory qualification failed: {failures}")


if __name__ == "__main__":
    main()
