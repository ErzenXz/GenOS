#!/usr/bin/env python3
"""Retain and replay F5 proofs independently of regenerable build output.

Only small raw campaign files are copied; images and temporary build trees are
never retained. Manifests preserve the original source/image/profile identities.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil

import test_fault_containment
import test_input_irq
import test_interrupt_admission
import test_irq_guards
import test_irq_cancellation
import test_irq_context
import test_irq_device
import test_irq_budget
import test_syscall_budget
import test_arch_table_access
import terminal_uart_fixture
import test_memory_access
from test_cpu_paging import validate_qmp

REQUIRED = {
    "guards": set(test_irq_guards.CASES),
    "containment": {"irq-pf", "irq-nmi", "irq-mce", "exception-pf",
                    "syscall-borrow", "irq-uart-exhaustion"},
    "input": {"input"},
    "memory": {"irq-deferred"},
    "admission": set(test_interrupt_admission.HALTS),
    "cancellation": {"cancellation"},
    "context": {"context"},
    "device": {"device"},
    "device-dynamic": {"device"},
    "syscall-budget": set(test_syscall_budget.CASES),
    "budget": set(test_irq_budget.CASES),
    # This archive predates CF's additional IDT/stack cases. Its inventory is
    # historical; expanding the live suite must not rewrite the required proof
    # set of an existing campaign. The live runner still executes every CASE.
    "tables": {"gdt-repeat", "tss-preclaimed", "if-enabled"},
    "entry": {"irq-pf", "irq-nmi", "ist-release-unowned"},
    "retirement": {"cancellation"},
}
VALIDATORS = {
    "guards": test_irq_guards.validate_log,
    "containment": test_fault_containment.validate_log,
    "memory": test_memory_access.validate_log,
    "admission": test_interrupt_admission.validate_log,
    "cancellation": lambda serial, case: test_irq_cancellation.validate_log(serial, allow_legacy=True),
    "context": lambda serial, case: test_irq_context.validate_log(serial),
    "device": lambda serial, case: test_irq_device.validate_log(serial, allow_legacy=True),
    "device-dynamic": lambda serial, case: test_irq_device.validate_log(serial),
    "budget": test_irq_budget.validate_log,
    "syscall-budget": test_syscall_budget.validate_log,
    "tables": test_arch_table_access.validate_log,
    "entry": test_fault_containment.validate_log,
    "retirement": lambda serial, case: test_irq_cancellation.validate_log(serial, allow_legacy=True),
}
RAW = {"build.log", "fixture.patch", "qemu-command.json", "qemu.log",
       "qmp.json", "serial.log"}
MAX_FILE_BYTES = 2 * 1024 * 1024


def digest(path: Path) -> str:
    if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_FILE_BYTES:
        raise ValueError(f"missing, linked or oversized artifact: {path}")
    return hashlib.sha256(path.read_bytes()).hexdigest()


def validate_containment_qmp(messages: list[dict], case: str, serial: str,
                             registers: str | None = None) -> None:
    """Replay the older containment request/response transcript format.

    Each connection negotiates capabilities and issues one command. Async
    events can precede its response; stopped/reset guests never qualify.
    """
    if not isinstance(messages, list) or not messages:
        raise ValueError("missing containment QMP transcript")
    pairs = []
    pending = None
    for record in messages:
        if not isinstance(record, dict) or len(record) != 1:
            raise ValueError("malformed containment QMP record")
        if "request" in record:
            if pending is not None or not isinstance(record["request"], dict):
                raise ValueError("overlapping or malformed containment QMP request")
            pending = record["request"]
        elif "response" in record:
            response = record["response"]
            if pending is None or not isinstance(response, dict):
                raise ValueError("unpaired containment QMP response")
            if "event" in response:
                if ("return" in response or "error" in response
                        or response["event"] in {"RESET", "STOP", "SHUTDOWN", "WATCHDOG", "GUEST_PANICKED"}):
                    raise ValueError("guest reset/stopped/exited during containment")
                continue
            if "error" in response or "return" not in response:
                raise ValueError("failed containment QMP command")
            pairs.append((pending, response["return"]))
            pending = None
        else:
            raise ValueError("unknown containment QMP record")
    if pending is not None or len(pairs) % 2:
        raise ValueError("incomplete containment QMP exchange")
    commands = []
    for index in range(0, len(pairs), 2):
        if pairs[index] != ({"execute": "qmp_capabilities"}, {}):
            raise ValueError("missing containment QMP capabilities acknowledgement")
        commands.append(pairs[index + 1])
    if not commands or commands[0][0] != {"execute": "query-kvm"}:
        raise ValueError("missing containment accelerator observation")
    if not isinstance(commands[0][1], dict) or commands[0][1].get("enabled") is not False:
        raise ValueError("containment evidence does not use the reference TCG backend")
    statuses = [value for request, value in commands if request == {"execute": "query-status"}]
    if len(statuses) != 1 or not isinstance(statuses[0], dict) or statuses[0].get("running") is not True or statuses[0].get("status") != "running":
        raise ValueError("missing exact final live containment status")
    inject = ({"execute": "inject-nmi"} if case == "irq-nmi" else
              {"execute": "human-monitor-command", "arguments": {"command-line": "mce 0 0 0xb200000000000000 0x5 0x0 0x0"}})
    body = commands[1:]
    if case in {"irq-nmi", "irq-mce"}:
        expected_result = {} if case == "irq-nmi" else ""
        if body != [(inject, expected_result), ({"execute": "query-status"}, statuses[0])]:
            raise ValueError("missing, failed or reordered containment injection")
    elif case in test_fault_containment.TRANSITIONS:
        register_request = {"execute": "human-monitor-command", "arguments": {"command-line": "info registers"}}
        injection = ({"execute": "inject-nmi"}, {})
        injections = [index for index, pair in enumerate(body) if pair == injection]
        if (len(injections) != 1 or injections[0] < 1
                or body[injections[0] + 1:] != [({"execute": "query-status"}, statuses[0])]
                or any(request != register_request or not isinstance(value, str)
                       for request, value in body[:injections[0]])
                or not isinstance(registers, str)
                or body[injections[0] - 1][1].replace("\r\n", "\n") != registers.replace("\r\n", "\n")):
            raise ValueError("missing, failed or unordered transition observation/injection")
        sites = re.findall(r"^ENTRY_TRANSITION_SITE rip=0x([0-9a-f]+)$", serial.replace("\r", ""), re.MULTILINE)
        if len(sites) != 1:
            raise ValueError("missing unique transition barrier")
        test_fault_containment.validate_transition_registers(registers, int(sites[0], 16), case)
    elif case == "irq-uart-exhaustion":
        register_request = {"execute": "human-monitor-command", "arguments": {"command-line": "info registers"}}
        status_positions = [i for i, pair in enumerate(body) if pair[0] == {"execute": "query-status"}]
        status_index = status_positions[0]
        if (status_index < 1 or status_index != len(body) - 2
                or any(request != register_request or not isinstance(value, str)
                       for i, (request, value) in enumerate(body) if i != status_index)
                or not isinstance(registers, str)
                or body[-1][1].replace("\r\n", "\n") != registers.replace("\r\n", "\n")):
            raise ValueError("missing or reordered terminal register observations")
        sites = re.findall(r"^ENTRY_TERMINAL_STOP rip=0x([0-9a-f]+)$", serial.replace("\r", ""), re.MULTILINE)
        if len(sites) != 1:
            raise ValueError("missing unique terminal stop address")
        # The runner permits earlier polls before the CPU reaches the halt.
        # Both observations straddling its final liveness sample must qualify.
        for value in (body[status_index - 1][1], body[-1][1]):
            terminal_uart_fixture.validate_registers(value, int(sites[0], 16))
    elif body != [({"execute": "query-status"}, statuses[0])]:
        raise ValueError("unexpected containment QMP command")


def inspect(directory: Path, family: str) -> tuple[str, dict[str, str]]:
    if directory.is_symlink() or family not in REQUIRED:
        raise ValueError("unsupported family or linked campaign")
    digest(directory / "manifest.json")
    manifest = json.loads((directory / "manifest.json").read_text())
    # Individual new campaigns may use the expanded live table suite; only
    # whole-archive verification is bound to the historical required inventory.
    supported_cases = (set(test_arch_table_access.CASES) if family == "tables"
                       else REQUIRED[family])
    case = manifest.get("case", "cancellation" if family == "retirement" else
                        "device" if family == "device-dynamic" else
                        family if family in {"input", "cancellation", "context", "device"} else None)
    if (manifest.get("status") != "passed" or manifest.get("source_clean") is not True
            or manifest.get("reference_environment_match") is not True
            or manifest.get("reference_profile") != "genos-q35-tcg-v4"
            or not re.fullmatch(r"[0-9a-f]{40}", manifest.get("commit", ""))
            or case not in supported_cases):
        raise ValueError("unqualified campaign identity/status/profile")
    for identity in ("image_sha256", "fixture_sha256", "firmware_sha256", "profile_sha256"):
        if not re.fullmatch(r"[0-9a-f]{64}", manifest.get(identity, "")):
            raise ValueError("missing image/fixture/environment identity")
    hashes = dict(manifest.get("files_sha256", {}))
    # Containment predates the shared files_sha256 manifest convention.
    if family in {"containment", "entry"}:
        hashes.update({name: value for key, value in manifest.items()
                       if key.endswith("_sha256")
                       and (name := key.removesuffix("_sha256")) in RAW | {"registers.log"}})
        hashes["fixture.patch"] = manifest.get("fixture_sha256", "")
    if not RAW <= hashes.keys():
        raise ValueError("manifest omits required raw artifacts")
    for name, expected in hashes.items():
        if Path(name).name != name or not re.fullmatch(r"[0-9a-f]{64}", expected):
            raise ValueError("unsafe artifact name or malformed digest")
        if digest(directory / name) != expected:
            raise ValueError(f"artifact hash mismatch: {name}")
    if hashes["fixture.patch"] != manifest.get("fixture_sha256"):
        raise ValueError("fixture identity mismatch")
    if (family in {"containment", "entry"}
            and (case == "irq-uart-exhaustion" or case in test_fault_containment.TRANSITIONS)
            and "registers.log" not in hashes):
        raise ValueError("terminal exhaustion lacks register observations")
    serial = (directory / "serial.log").read_text()
    if family == "input":
        test_input_irq.validate_log(serial)
        test_input_irq.validate_qmp(json.loads((directory / "qmp.json").read_text()))
    else:
        VALIDATORS[family](serial, case)
        messages = json.loads((directory / "qmp.json").read_text())
        if family in {"containment", "entry"}:
            registers = ((directory / "registers.log").read_text()
                         if case == "irq-uart-exhaustion" or case in test_fault_containment.TRANSITIONS else None)
            validate_containment_qmp(messages, case, serial, registers)
        elif family == "memory":
            # The allocator delay fixture injects a real keyboard byte through
            # the input harness while the allocation/zeroing borrow is live.
            test_input_irq.validate_qmp(messages)
        else:
            validate_qmp(messages)
    hashes["manifest.json"] = digest(directory / "manifest.json")
    return case, hashes


def retain(source: Path, destination: Path, family: str) -> None:
    case, hashes = inspect(source, family)
    target = destination / family / case
    # Do not overwrite earlier evidence, even if a later run passed too.
    if target.exists():
        raise ValueError(f"evidence already retained: {target}")
    target.mkdir(parents=True)
    try:
        for name in hashes:
            shutil.copyfile(source / name, target / name)
        inspect(target, family)
    except BaseException:
        shutil.rmtree(target)
        raise


def verify(destination: Path) -> int:
    count = 0
    for family, cases in REQUIRED.items():
        directory = destination / family
        if not directory.is_dir() or {path.name for path in directory.iterdir()} != cases:
            raise ValueError(f"incomplete or unexpected {family} evidence")
        for case in sorted(cases):
            actual, _ = inspect(directory / case, family)
            if actual != case:
                raise ValueError("directory/case identity mismatch")
            count += 1
    return count


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--retain", nargs=2, metavar=("FAMILY", "DIRECTORY"), action="append", default=[])
    parser.add_argument("--verify", action="store_true")
    parser.add_argument("--destination", type=Path,
                        default=Path(__file__).resolve().parents[1] / "docs/evidence/f5")
    options = parser.parse_args()
    if not options.retain and not options.verify:
        parser.error("select --retain or --verify")
    for family, directory in options.retain:
        retain(Path(directory), options.destination, family)
    if options.verify:
        print(f"F5_EVIDENCE_OK cases={verify(options.destination)}")


if __name__ == "__main__":
    main()
