#!/usr/bin/env python3
"""Run real CPU exception probes in a disposable, auditable source fixture.

The fixture changes only the deliberate probe instruction and its expected
result. Production exception dispatch and process cleanup are never patched.
Run from a full checkout with the repository's normal build dependencies.
"""
from __future__ import annotations

import argparse
from copy import deepcopy
import difflib
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tarfile
import time

import cpu_backend
from reference_vm import environment, load_profile, qemu_args

VECTORS = {"de": 0, "ud": 6, "gp": 13, "pf": 14, "mf": 16, "xm": 19}
FEATURE_PROFILES = {"base": (0, 0), "smep": (1, 0), "smap": (0, 1), "both": (1, 1)}
USER_PROTECTIONS = {"nx-data", "nx-stack", "nx-heap", "heap-unmapped", "user-text-write", "user-guard"}
PROTECTIONS = USER_PROTECTIONS | {"wp", "kernel-text", "smep", "smap", "failed-protect"}
ALIAS_PROTECTIONS = {"alias-rx", "alias-ro", "direct-nx"}
PROTECTIONS |= ALIAS_PROTECTIONS
VECTORS.update({fault: 14 for fault in PROTECTIONS})
FRAME = re.compile(
    r"^EXCEPTION_FRAME vector=(\d+) cpl=(\d+)"
    r" error=0x([0-9a-fA-F]+) rip=0x([0-9a-fA-F]+)"
    r" cs=0x([0-9a-fA-F]+) rflags=0x([0-9a-fA-F]+)"
    r" rsp=0x([0-9a-fA-F]+) ss=0x([0-9a-fA-F]+)"
    r" cr2=0x([0-9a-fA-F]+)$", re.MULTILINE,
)
GUARD_WRITE = "write_volatile(runtime::STACK_GUARD as *mut u64, token);"
USER_READY = ("USER_RECLAIM_OK", "USER_PREEMPT_OK", "USER_FAULT_ISOLATED",
              "USER_ISOLATION_OK", "USERMODE_READY")


def replace_once(text: str, old: str, new: str) -> str:
    if text.count(old) != 1:
        raise ValueError(f"fixture anchor must occur exactly once: {old!r}")
    return text.replace(old, new, 1)


def instruction(fault: str, mode: str) -> str:
    if fault in ALIAS_PROTECTIONS:
        access = ('core::arch::asm!("call {target}", target = in(reg) frame.address(), clobber_abi("C"));'
                  if fault == "direct-nx" else 'core::ptr::write_volatile(frame.address() as *mut u8, 0);')
        return ('let space = paging::create_user_address_space().expect("probe root"); '
                'let other = paging::create_user_address_space().expect("foreign root"); '
                'let frame = paging::allocate_zeroed_frame(space).expect("probe frame"); '
                'core::ptr::write_bytes(frame.address() as *mut u8, 0xc3, 4096); '
                'assert_eq!(core::ptr::read_volatile(frame.address() as *const u8), 0xc3); '
                'let before = memory::allocated_frames(); '
                'assert_eq!(paging::map_user_page(space, paging::USER_CODE, frame, true, true), Err(paging::PagingError::InvalidAddress)); '
                'assert_eq!(paging::map_user_page(other, paging::USER_CODE, frame, true, false), Err(paging::PagingError::InvalidAddress)); '
                'assert_eq!(memory::allocated_frames(), before); '
                'assert_eq!(core::ptr::read_volatile(frame.address() as *const u8), 0xc3); '
                'paging::destroy_user_address_space(other).expect("foreign root cleanup"); '
                'serial::println("CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true"); '
                f'paging::map_user_page(space, paging::USER_CODE, frame, {str(fault == "direct-nx").lower()}, {str(fault == "alias-rx").lower()}).expect("probe map"); '
                + target_marker('frame.address()') + access)
    if fault in {"nx-heap", "heap-unmapped"}:
        prepare = ('let heap = runtime::heap_map(1); if heap != 0x400000010000 { return 253; } '
                   'core::ptr::write_volatile(heap as *mut u8, 0xc3); '
                   'if core::ptr::read_volatile(heap as *const u8) != 0xc3 { return 253; } ')
        if fault == "heap-unmapped":
            return prepare + ('if runtime::heap_unmap(heap, 1) != 0 { return 253; } '
                              'if runtime::heap_map(1) != heap { return 253; } '
                              'if core::ptr::read_volatile(heap as *const u8) != 0 { return 253; } '
                              'core::ptr::write_volatile(heap as *mut u8, 0x5a); '
                              'if core::ptr::read_volatile(heap as *const u8) != 0x5a { return 253; } '
                              'if runtime::heap_unmap(heap, 1) != 0 { return 253; } '
                              'core::ptr::write_volatile(heap as *mut u8, 0x5a);')
        return prepare + 'core::arch::asm!("call {target}", target = in(reg) heap, clobber_abi("C"));'
    if fault == "user-text-write":
        return 'core::ptr::write_volatile(0x400000001000 as *mut u8, 0);'
    if fault == "user-guard":
        return GUARD_WRITE
    if fault == "failed-protect":
        return ('let target = arch::init as *const () as u64; '
                'let before = memory::allocated_frames(); '
                'assert_eq!(paging::protect_kernel_page(target & !4095, true, true), Err(paging::PagingError::InvalidAddress)); '
                'assert_eq!(paging::protect_kernel_page(target & !4095, true, false), Err(paging::PagingError::InvalidAddress)); '
                'assert_eq!(memory::allocated_frames(), before); '
                'serial::println("CPU_PROTECTION_CHANGE_DENIED unchanged=true"); '
                + target_marker('target') + 'core::ptr::write_volatile(target as *mut u8, 0);')
    if fault == "nx-data":
        return 'core::arch::asm!("call {target}", target = in(reg) core::ptr::addr_of!(PROCESS_DATA), clobber_abi("C"));'
    if fault == "nx-stack":
        return 'core::arch::asm!("call {target}", target = in(reg) (runtime::STACK_GUARD + 0x1000), clobber_abi("C"));'
    if fault == "wp":
        return (target_marker('arch::idt_address()') + 'core::ptr::write_volatile(arch::idt_address() as *mut u64, 0);')
    if fault == "kernel-text":
        return (target_marker('arch::init as *const () as u64') + 'core::ptr::write_volatile(arch::init as *const () as *mut u8, 0);')
    if fault in {"smep", "smap"}:
        access = ('core::arch::asm!("call {target}", target = in(reg) paging::USER_CODE, clobber_abi("C"));'
                  if fault == "smep" else
                  'core::arch::asm!("mov rax, [{target}]", target = in(reg) paging::USER_CODE, out("rax") _, options(nostack));')
        return ('let space = paging::create_user_address_space().expect("probe root"); '
                'let frame = paging::allocate_zeroed_frame(space).expect("probe frame"); '
                'core::ptr::write_bytes(frame.address() as *mut u8, 0xc3, 4096); '
                'paging::map_user_page(space, paging::USER_CODE, frame, false, true).expect("probe map"); '
                'paging::activate(space); ' + target_marker('paging::USER_CODE') + access)
    if fault == "de":
        return ('core::arch::asm!("xor eax, eax", "xor edx, edx", "div rax", '
                'out("rax") _, out("rdx") _, options(nostack));')
    if fault == "ud":
        # Do not mark noreturn: the probe's failure sentinel must remain compiled.
        return 'core::arch::asm!("ud2", options(nostack));'
    if fault == "gp":
        if mode == "user":
            return 'core::arch::asm!("cli", options(nostack));'
        return ('core::arch::asm!("mov ax, 0x38", "mov ds, ax", '
                'out("rax") _, options(nostack));')
    if fault == "mf":
        return ('let control = 0x037eu16; '
                'core::arch::asm!("fninit", "fldcw [{control}]", "fldz", "fldz", '
                '"fdivp st(1), st(0)", "fwait", control = in(reg) &control, options(nostack));')
    if fault == "xm":
        return ('let control = 0x1f00u32; '
                'core::arch::asm!("ldmxcsr [{control}]", "xorps xmm0, xmm0", '
                '"divss xmm0, xmm0", control = in(reg) &control, options(nostack));')
    if mode == "user":
        return GUARD_WRITE
    return ('core::arch::asm!("mov rax, 0x00007ffffffff000", "mov [rax], rax", '
            'out("rax") _, options(nostack));')


def target_marker(expression: str) -> str:
    return ('serial::print("CPU_PROTECTION_PROBE_TARGET address=0x"); '
            f'serial::print_hex({expression}); serial::println(""); ')


def patch_fixture(root: Path, mode: str, fault: str) -> str:
    vector = VECTORS[fault]
    # Keep this fixture scoped to exactly one deliberate exception. The aggregate
    # validation suite independently requires the XSTATE stress probe, whose
    # two later faults would otherwise race this harness's settling interval.
    changes: dict[str, list[tuple[str, str]]] = {
        "kernel/src/userspace.rs": [("if !xstate_probe::run() {", "if false /* isolated exception fixture */ {")]
    }
    if mode == "user" and fault != "pf":
        changes["userspace/init/src/main.rs"] = [(GUARD_WRITE, instruction(fault, mode))]
        changes["kernel/src/userspace.rs"] += [
            ("const FAULT_EXIT_CODE: u8 = 128 + 14;", f"const FAULT_EXIT_CODE: u8 = 128 + {vector};"),
            ("faulting.fault_vector == 14", f"faulting.fault_vector == {vector}"),
            ("faulting.fault_error == 0x6", f"faulting.fault_error == {0x15 if fault.startswith('nx-') else 6 if fault in {'heap-unmapped', 'user-guard'} else 7 if fault == 'user-text-write' else 0}"),
            ("faulting.fault_address == paging::USER_STACK_GUARD",
             "faulting.fault_address == " + ({"nx-data": "paging::USER_DATA", "nx-stack": "paging::USER_STACK_BOTTOM", "nx-heap": "kernel::user_heap::BASE", "heap-unmapped": "kernel::user_heap::BASE", "user-text-write": "paging::USER_CODE", "user-guard": "paging::USER_STACK_GUARD"}.get(fault, "0"))),
        ]
    if mode == "user" and fault in {"nx-heap", "heap-unmapped"}:
        # Heap syscalls resume through the real coordinator. Keep healthy peers
        # spinning for eight actual timer preemptions so the original strict
        # fault-first/zero-yield/16-preemption/48-switch checks remain unchanged.
        # The additional syscall sequence uses size optimization, as the shell
        # already does. Preserve init's one-page linker budget and layout.
        changes["Cargo.toml"] = [("[profile.userspace.package.genos-shell]",
                                  '[profile.userspace.package.genos-init]\nopt-level = "z"\n\n'
                                  "[profile.userspace.package.genos-shell]")]
        changes["userspace/init/src/main.rs"].append((
            "while unsafe { read_volatile(addr_of!(PROCESS_DATA.header.preemptions)) } == 0 {",
            "while unsafe { read_volatile(addr_of!(PROCESS_DATA.header.preemptions)) } < "
            "if matches!(token >> TOKEN_MODE_SHIFT, 1 | 2) { 8 } else { 1 } {"))
    if mode == "kernel":
        anchor = '    // The modern VirtIO network path uses MSI-X for normal RX/TX completion.' if fault in PROTECTIONS else "    interrupts::init();"
        probe = ((anchor + '\n' if fault not in PROTECTIONS else '') +
                 '    serial::println("KERNEL_EXCEPTION_PROBE_ARMED");\n'
                 '    // SAFETY: isolated validation fixture deliberately faults the CPU.\n'
                 f'    unsafe {{ {instruction(fault, mode)} }}\n'
                 '    serial::println("KERNEL_EXCEPTION_PROBE_RETURNED");\n'
                 '    arch::halt_loop();\n' + (anchor if fault in PROTECTIONS else ''))
        changes["kernel/src/main.rs"] = [(anchor, probe)]
    patches = []
    for relative, replacements in changes.items():
        path = root / relative
        before = path.read_text()
        after = before
        for old, new in replacements:
            after = replace_once(after, old, new)
        path.write_text(after)
        patches.extend(difflib.unified_diff(before.splitlines(True), after.splitlines(True),
                                           fromfile=f"a/{relative}", tofile=f"b/{relative}"))
    return "".join(patches)


def cpu_variant(feature_profile: str) -> str:
    smep, smap = FEATURE_PROFILES[feature_profile]
    return f'qemu64-v1,smep={"on" if smep else "off"},smap={"on" if smap else "off"}'


def apply_cpu_variant(manifest: dict, feature_profile: str) -> None:
    actual_cpu = cpu_variant(feature_profile)
    if actual_cpu != manifest["cpu_model"]:
        manifest["reference_mismatches"].append("cpu_variant")
        manifest["reference_environment_match"] = False
        manifest["execution_profile"] = f"{manifest['reference_profile']}-protection-{feature_profile}"
    manifest["cpu_model"] = actual_cpu


def protection_cases(feature_profile: str) -> list[tuple[str, str]]:
    smep, smap = FEATURE_PROFILES[feature_profile]
    return [("user" if fault in USER_PROTECTIONS else "kernel", fault)
            for fault in sorted(PROTECTIONS)
            if (fault != "smep" or smep) and (fault != "smap" or smap)]


def validate_log(log: str, mode: str, fault: str, feature_profile: str = "both") -> None:
    log = log.replace("\r", "")
    frames = FRAME.findall(log)
    if len(frames) != 1:
        raise ValueError(f"expected exactly one complete exception frame, found {len(frames)}")
    vector, cpl = map(int, frames[0][:2])
    error, rip, cs, flags, rsp, ss, cr2 = (int(value, 16) for value in frames[0][2:])
    expected_cpl = 3 if mode == "user" else 0
    if (vector, cpl) != (VECTORS[fault], expected_cpl):
        raise ValueError(f"wrong fault identity: vector={vector}, cpl={cpl}")
    if cs & 3 != expected_cpl or ss & 3 != expected_cpl or not rip or not rsp or not flags & 2:
        raise ValueError("invalid saved privilege, instruction, stack or reserved flags bit")
    expected_error = {"de": 0, "ud": 0, "gp": 0 if mode == "user" else 0x38,
                      "pf": 6 if mode == "user" else 2, "nx-data": 0x15, "nx-stack": 0x15,
                      "wp": 3, "kernel-text": 3, "smep": 0x11, "smap": 1,
                      "alias-rx": 3, "alias-ro": 3, "direct-nx": 0x11,
                      "nx-heap": 0x15, "heap-unmapped": 6, "user-text-write": 7, "user-guard": 6, "failed-protect": 3,
                      "mf": 0, "xm": 0}[fault]
    if error != expected_error or (VECTORS[fault] != 14 and cr2 != 0):
        raise ValueError("wrong normalized error code or fault address policy")
    if VECTORS[fault] == 14 and cr2 == 0:
        raise ValueError("page fault did not retain its nonzero fault address")
    lines = log.splitlines()
    entry = "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated"
    frame_line = FRAME.search(log).group(0)
    if lines.count(entry) != 1 or lines.index(entry) >= lines.index(frame_line):
        raise ValueError("normalized entry must be installed exactly once before the fault")
    if fault in PROTECTIONS:
        if (mode, fault) not in protection_cases(feature_profile):
            raise ValueError("protection probe requires a feature disabled in this profile")
        smep, smap = FEATURE_PROFILES[feature_profile]
        for marker in (f"CPU_PROTECTIONS_READY nx=1 wp=1 smep={smep} smap={smap}", "IDT_READONLY_READY"):
            if lines.count(marker) != 1 or lines.index(marker) >= lines.index(frame_line):
                raise ValueError("CPU protections must be enabled exactly once before the fault")
        for marker in (["CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true"] if fault in ALIAS_PROTECTIONS else
                       ["CPU_PROTECTION_CHANGE_DENIED unchanged=true"] if fault == "failed-protect" else []):
            if lines.count(marker) != 1 or lines.index(marker) >= lines.index(frame_line):
                raise ValueError("missing, duplicated or late failed protection proof")
        if fault in ALIAS_PROTECTIONS:
            marker = "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx"
            if lines.count(marker) != 1 or lines.index(marker) >= lines.index(frame_line):
                raise ValueError("physical alias policy must precede the fault")
        if mode == "user":
            expected_address = {"nx-data": 0x400000002000, "nx-stack": 0x40000000c000, "nx-heap": 0x400000010000, "heap-unmapped": 0x400000010000, "user-text-write": 0x400000001000, "user-guard": 0x40000000b000}[fault]
        else:
            targets = re.findall(r"^CPU_PROTECTION_PROBE_TARGET address=0x([0-9a-fA-F]+)$", log, re.MULTILINE)
            if len(targets) != 1:
                raise ValueError("missing or duplicate intended protection fault address")
            target_line = "CPU_PROTECTION_PROBE_TARGET address=0x" + targets[0]
            denial = ("CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true" if fault in ALIAS_PROTECTIONS else
                      "CPU_PROTECTION_CHANGE_DENIED unchanged=true" if fault == "failed-protect" else None)
            if denial and lines.index(denial) >= lines.index(target_line):
                raise ValueError("failed protection proof must precede the intended fault target")
            if lines.index(target_line) >= lines.index(frame_line):
                raise ValueError("intended fault target was announced after the fault")
            expected_address = int(targets[0], 16)
            if fault in {"smep", "smap"} and expected_address != 0x400000001000:
                raise ValueError("protection probe did not target its user mapping")
        if cr2 != expected_address:
            raise ValueError("protection fault came from a different address")
    if mode == "user":
        terminated = (f"USER_FAULT_TERMINATED pid=1 vector={vector} error=0x{error:x}"
                      f" rip=0x{rip:x} cr2=0x{cr2:x}")
        required = (frame_line, terminated, *USER_READY)
        if (any(lines.count(marker) != 1 for marker in required)
                or "EXCEPTION_FATAL_HALT" in lines
                or sum(line.startswith("USER_FAULT_TERMINATED ") for line in lines) != 1):
            raise ValueError("exact fault identity, isolation or reclamation proof missing or duplicated")
        if [lines.index(marker) for marker in required] != sorted(lines.index(marker) for marker in required):
            raise ValueError("fault termination and cleanup evidence is out of order")
    else:
        required = ("KERNEL_EXCEPTION_PROBE_ARMED", frame_line, "EXCEPTION_FATAL_HALT")
        if (any(lines.count(marker) != 1 for marker in required)
                or "KERNEL_EXCEPTION_PROBE_RETURNED" in lines or "GENOS_READY" in lines):
            raise ValueError("kernel exception returned, continued boot, or failed to halt explicitly")
        if [lines.index(marker) for marker in required] != sorted(lines.index(marker) for marker in required):
            raise ValueError("kernel fault occurred before arming or after claimed halt")


def firmware_path() -> Path:
    override = os.environ.get("GENOS_OVMF_CODE") or os.environ.get("OVMF_CODE")
    if override:
        path = Path(override)
        if not path.is_file():
            raise FileNotFoundError("explicit firmware override does not name a readable file")
        return path
    candidates = [
        Path("/usr/share/OVMF/OVMF_CODE.fd"), Path("/usr/share/OVMF/OVMF_CODE_4M.fd"),
        Path("/usr/share/edk2/ovmf/OVMF_CODE.fd"),
        Path("/opt/homebrew/share/qemu/edk2-x86_64-code.fd"),
        Path("/usr/local/share/qemu/edk2-x86_64-code.fd"),
    ]
    for path in candidates:
        if path.is_file():
            return path
    raise FileNotFoundError("install OVMF or set OVMF_CODE to its code firmware file")


def boot(root: Path, evidence: Path, mode: str, fault: str, timeout: int,
         backend: str = "tcg", feature_profile: str = "both") -> list[str]:
    log_path = evidence / "serial.log"
    profile = load_profile(root)
    # Evidence directories can exceed AF_UNIX's path limit on macOS.
    temporary_channel = tempfile.TemporaryDirectory(prefix="genos-qmp-", dir="/tmp")
    channel = Path(temporary_channel.name) / "qmp.sock"
    transcript = []
    args = qemu_args(root=root, backend=backend)
    if backend == "tcg":
        args[args.index("-cpu") + 1] = cpu_variant(feature_profile)
    elif feature_profile != "both":
        raise ValueError("mixed protection profiles require the TCG variant")
    args += [
            "-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
            "-drive", profile["boot_drive"] + ",file=build/genos.img", "-net", "none",
            "-display", "none", "-monitor", "none", "-serial", f"file:{log_path}",
            "-qmp", f"unix:{channel},server=on,wait=off",
            "-no-reboot"]
    (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
    with (evidence / "qemu.log").open("w") as output:
        process = subprocess.Popen(args, cwd=root, stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + timeout
            accelerator_verified = False
            marker = "USERMODE_READY" if mode == "user" else "EXCEPTION_FATAL_HALT"
            while time.monotonic() < deadline:
                log = log_path.read_text(errors="replace") if log_path.exists() else ""
                if process.poll() is not None:
                    raise RuntimeError(f"QEMU exited unexpectedly: {process.returncode}")
                if not accelerator_verified and channel.exists():
                    accelerator = cpu_backend.qmp_command(channel, {"execute": "query-kvm"}, transcript)
                    cpu_backend.verify_accelerator(backend, accelerator)
                    accelerator_verified = True
                if marker in log and accelerator_verified:
                    # A double/triple fault must not count as a deliberate halt.
                    # -no-reboot makes a reset observable as process exit.
                    time.sleep(0.5)
                    if (process.poll() is not None
                            or not cpu_backend.qmp_command(channel, {"execute": "query-status"}, transcript)["running"]):
                        raise RuntimeError("QEMU reset/exited after the apparent success marker")
                    validate_log(log_path.read_text(errors="replace"), mode, fault, feature_profile)
                    return args
                time.sleep(0.05)
            raise TimeoutError(f"no {marker} within {timeout}s; see {log_path}")
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            (evidence / "qmp.json").write_text(json.dumps(transcript, indent=2) + "\n")
            temporary_channel.cleanup()


def command_output(args: list[str], cwd: Path) -> str:
    result = subprocess.run(args, cwd=cwd, text=True, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, check=True, timeout=30)
    return result.stdout.strip()


def require_clean_source(source: Path) -> str:
    status = command_output(["git", "status", "--porcelain", "--untracked-files=normal"], source)
    if status:
        raise ValueError("CPU evidence requires committed source; commit tracked and untracked changes before running")
    return command_output(["git", "rev-parse", "HEAD"], source)


def run_profile_boots(root: Path, evidence: Path, manifest: dict, profiles: list[str],
                      environment_info: dict, timeout: int, backend: str) -> None:
    matrix = manifest["feature_profile"] == "all"
    failed = {}
    for profile in profiles:
        directory = evidence / profile if matrix else evidence
        directory.mkdir(exist_ok=True)
        case = {**deepcopy(manifest), **deepcopy(environment_info),
                "feature_profile": profile, "status": "incomplete"}
        if backend == "tcg":
            apply_cpu_variant(case, profile)
        case["cpu_variant"] = case["cpu_model"]
        try:
            boot(root, directory, manifest["mode"], manifest["fault"], timeout,
                 backend=backend, feature_profile=profile)
            case["status"] = "passed"
        except Exception as error:
            case.update(status="failed", failure=f"{type(error).__name__}: {error}")
            failed[profile] = case["failure"]
        finally:
            for name in ("serial.log", "qemu.log", "qmp.json", "qemu-command.json"):
                artifact = directory / name
                if artifact.is_file():
                    case[name + "_sha256"] = hashlib.sha256(artifact.read_bytes()).hexdigest()
            if matrix:
                case.pop("build_environment", None)
                case["build_evidence"] = ".."
                (directory / "manifest.json").write_text(json.dumps(case, indent=2) + "\n")
            else:
                manifest.update(case)
    if matrix:
        manifest["profiles"] = profiles
    if failed:
        manifest["profile_failures"] = failed
        raise RuntimeError("CPU access profiles failed: " + ",".join(failed))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("user", "kernel"), required=True)
    parser.add_argument("--fault", choices=VECTORS, required=True)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--cpu-backend", choices=("tcg", "kvm"), default="tcg")
    parser.add_argument("--run-id", default=None)
    parser.add_argument("--feature-profile", choices=[*FEATURE_PROFILES, "all"], default="both")
    options = parser.parse_args()
    if options.run_id is not None and (not options.run_id.isascii() or not options.run_id.isdigit() or len(options.run_id) > 32):
        parser.error("run-id must be 1–32 ASCII digits")
    profiles = list(FEATURE_PROFILES) if options.feature_profile == "all" else [options.feature_profile]
    profiles = [profile for profile in profiles if options.fault not in PROTECTIONS
                or (options.mode, options.fault) in protection_cases(profile)]
    if not profiles:
        parser.error("this protection probe is not defined for the selected privilege level")
    if options.cpu_backend != "tcg" and profiles != ["both"]:
        parser.error("mixed protection profiles require the TCG variant")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.run(["git", "archive", "--format=tar", commit], cwd=source,
                             stdout=subprocess.PIPE, check=True, timeout=30).stdout
    evidence = source / "build" / "exception-evidence" / f"{options.mode}-{options.fault}" / (options.run_id or str(time.time_ns()))
    evidence.mkdir(parents=True, exist_ok=False)
    manifest = {"mode": options.mode, "fault": options.fault, "status": "incomplete",
                "cpu_backend": options.cpu_backend, "feature_profile": options.feature_profile}
    try:
        manifest["cpu_backend_preflight"] = cpu_backend.preflight(options.cpu_backend)
        environment_info = environment(firmware_path(), source, backend=options.cpu_backend)
        if options.feature_profile == "all":
            manifest["build_environment"] = environment_info
        else:
            manifest.update(environment_info)
        manifest.update({"commit": commit, "source_clean": True,
                         "rust": command_output(["rustc", "-Vv"], source),
                         "qemu": command_output(["qemu-system-x86_64", "--version"], source)})
        with tempfile.TemporaryDirectory(prefix="genos-exception-") as temporary:
            root = Path(temporary) / "source"
            root.mkdir()
            with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as source_archive:
                source_archive.extractall(root, filter="data")
            patch = patch_fixture(root, options.mode, options.fault)
            (evidence / "fixture.patch").write_text(patch)
            manifest["fixture_sha256"] = hashlib.sha256(patch.encode()).hexdigest()
            with (evidence / "build.log").open("w") as output:
                subprocess.run(["cargo", "xtask", "build-test"], cwd=root, stdout=output,
                               stderr=subprocess.STDOUT, check=True, timeout=600)
            image = root / "build/genos.img"
            manifest["image_sha256"] = hashlib.sha256(image.read_bytes()).hexdigest()
            run_profile_boots(root, evidence, manifest, profiles, environment_info,
                              options.timeout, options.cpu_backend)
            manifest["status"] = "passed"
    except Exception as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        for name in ("serial.log", "qemu.log", "build.log", "qmp.json", "qemu-command.json"):
            artifact = evidence / name
            if artifact.is_file():
                manifest[name + "_sha256"] = hashlib.sha256(artifact.read_bytes()).hexdigest()
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"EXCEPTION_PROBE_OK mode={options.mode} fault={options.fault}")


if __name__ == "__main__":
    main()
