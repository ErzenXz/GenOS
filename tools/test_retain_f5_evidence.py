"""Regression tests for lost/truncated/falsified F5 evidence retention."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from retain_f5_evidence import inspect, retain, verify, validate_containment_qmp
from test_cpu_paging import STATUS_ID
from test_kernel_elf import CAPABILITIES_ID, START_ID
from test_irq_guards_harness import good
from test_fault_containment_harness import valid_log as containment_log
from test_irq_cancellation_harness import good as cancellation_log
from test_memory_access_harness import valid_log as memory_log
from test_input_irq import KEY_ID


def containment_qmp(case, registers=None):
    commands = [({"execute": "query-kvm"}, {"enabled": False, "present": False})]
    if case == "irq-nmi":
        commands.append(({"execute": "inject-nmi"}, {}))
    if case == "irq-mce":
        commands.append(({"execute": "human-monitor-command", "arguments": {
            "command-line": "mce 0 0 0xb200000000000000 0x5 0x0 0x0"}}, ""))
    register_request = {"execute": "human-monitor-command", "arguments": {"command-line": "info registers"}}
    if case == "irq-uart-exhaustion":
        commands.append((register_request, registers))
    commands.append(({"execute": "query-status"}, {"status": "running", "running": True}))
    if case == "irq-uart-exhaustion":
        commands.append((register_request, registers))
    records = []
    for request, response in commands:
        records += [{"request": {"execute": "qmp_capabilities"}}, {"response": {"return": {}}},
                    {"request": request}, {"response": {"return": response}}]
    return records


REGISTERS = "HLT=1 RIP=0000000000400002 RCX=0000000000000000 R12=000000000000000e R15=0000000000000020\n"


class RetainedF5Tests(unittest.TestCase):
    def test_complete_historical_archive_replays(self):
        archive = Path(__file__).resolve().parents[1] / "docs/evidence/f5"
        self.assertEqual(verify(archive), 39)

    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.source = self.root / "source"
        self.source.mkdir()
        qmp = [{"QMP": {}}, {"return": {}, "id": CAPABILITIES_ID},
               {"event": "RESUME"}, {"return": {}, "id": START_ID},
               {"return": {"status": "running", "running": True}, "id": STATUS_ID}]
        files = {"serial.log": good("irq-network"), "build.log": "compiled\n",
                 "qemu.log": "", "qmp.json": json.dumps(qmp), "qemu-command.json": "[]\n",
                 "fixture.patch": "fixture\n"}
        for name, content in files.items():
            (self.source / name).write_text(content)
        self.manifest = {"status": "passed", "source_clean": True,
                         "reference_profile": "genos-q35-tcg-v4",
                         "image_sha256": "b" * 64, "firmware_sha256": "c" * 64,
                         "profile_sha256": "d" * 64,
                         "reference_environment_match": True, "commit": "a" * 40,
                         "case": "irq-network", "files_sha256": {
                             name: hashlib.sha256(content.encode()).hexdigest()
                             for name, content in files.items()}}
        self.manifest["fixture_sha256"] = self.manifest["files_sha256"]["fixture.patch"]
        self.write_manifest()

    def write_manifest(self):
        (self.source / "manifest.json").write_text(json.dumps(self.manifest))

    def test_retention_survives_source_removal_and_refuses_replacement(self):
        destination = self.root / "retained"
        retain(self.source, destination, "guards")
        target = destination / "guards/irq-network"
        self.assertEqual(inspect(target, "guards")[0], "irq-network")
        for path in self.source.iterdir():
            path.unlink()
        self.source.rmdir()
        self.assertEqual(inspect(target, "guards")[0], "irq-network")
        with self.assertRaises(ValueError):
            retain(target, destination, "guards")

    def test_failed_dirty_wrong_profile_and_case_are_not_qualification(self):
        for key, value in [("status", "failed"), ("status", "incomplete"),
                           ("source_clean", False), ("reference_environment_match", False),
                           ("commit", "main"), ("case", "not-a-case")]:
            old = self.manifest[key]
            self.manifest[key] = value
            self.write_manifest()
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                inspect(self.source, "guards")
            self.manifest[key] = old

    def test_missing_or_truncated_raw_file_cannot_repeat_previous_availability_error(self):
        for name in ["serial.log", "build.log", "qemu.log", "qmp.json", "fixture.patch"]:
            path = self.source / name
            saved = path.read_bytes()
            path.unlink()
            with self.subTest(name=name), self.assertRaises(ValueError):
                inspect(self.source, "guards")
            path.write_bytes(saved + b"changed")
            with self.assertRaises(ValueError):
                inspect(self.source, "guards")
            path.write_bytes(saved)

    def test_omitted_hash_path_traversal_symlink_and_size_budget_fail(self):
        hashes = self.manifest["files_sha256"]
        saved = dict(hashes)
        del hashes["serial.log"]
        self.write_manifest()
        with self.assertRaises(ValueError):
            inspect(self.source, "guards")
        hashes.update(saved)
        hashes["../outside"] = "0" * 64
        self.write_manifest()
        with self.assertRaises(ValueError):
            inspect(self.source, "guards")
        del hashes["../outside"]
        self.write_manifest()
        serial = self.source / "serial.log"
        serial.rename(self.root / "outside")
        serial.symlink_to(self.root / "outside")
        with self.assertRaises(ValueError):
            inspect(self.source, "guards")
        serial.unlink()
        (self.root / "outside").rename(serial)
        with patch("retain_f5_evidence.MAX_FILE_BYTES", 1), self.assertRaises(ValueError):
            inspect(self.source, "guards")

    def test_matching_hash_does_not_make_fabricated_serial_proof_pass(self):
        path = self.source / "serial.log"
        path.write_text(good("irq-network") + "continued\n")
        self.manifest["files_sha256"]["serial.log"] = hashlib.sha256(path.read_bytes()).hexdigest()
        self.write_manifest()
        with self.assertRaises(ValueError):
            inspect(self.source, "guards")

    def test_failed_copy_removes_partial_destination(self):
        destination = self.root / "retained"
        with patch("retain_f5_evidence.shutil.copyfile", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                retain(self.source, destination, "guards")
        self.assertFalse((destination / "guards/irq-network").exists())
        retain(self.source, destination, "guards")
        with self.assertRaises(ValueError):
            verify(destination)

    def set_artifact(self, name, content):
        (self.source / name).write_text(content)
        self.manifest["files_sha256"][name] = hashlib.sha256(content.encode()).hexdigest()

    def test_containment_replay_rejects_self_consistent_missing_stopped_or_failed_qmp(self):
        self.manifest["case"] = "irq-pf"
        self.set_artifact("serial.log", containment_log("irq-pf"))
        for messages in [[], containment_qmp("irq-pf")]:
            self.set_artifact("qmp.json", json.dumps(messages))
            self.write_manifest()
            if messages:
                self.assertEqual(inspect(self.source, "containment")[0], "irq-pf")
            else:
                with self.assertRaises(ValueError):
                    inspect(self.source, "containment")
        for response in [{"status": "paused", "running": False}, {"status": "running"}]:
            messages = containment_qmp("irq-pf")
            messages[-1]["response"]["return"] = response
            self.set_artifact("qmp.json", json.dumps(messages))
            self.write_manifest()
            with self.assertRaises(ValueError):
                inspect(self.source, "containment")
        for mutate in [lambda messages: messages.pop(),
                       lambda messages: messages[-1].update(response={"error": {"class": "GenericError"}}),
                       lambda messages: messages.insert(-1, {"response": {"event": "RESET"}})]:
            messages = containment_qmp("irq-pf")
            mutate(messages)
            with self.assertRaises(ValueError):
                validate_containment_qmp(messages, "irq-pf", containment_log("irq-pf"))

    def test_containment_injection_and_uart_registers_are_replayed(self):
        for case in ["irq-nmi", "irq-mce"]:
            messages = containment_qmp(case)
            validate_containment_qmp(messages, case, containment_log(case))
            if case == "irq-mce":
                messages.insert(7, {"response": {"event": "MEMORY_FAILURE"}})
                validate_containment_qmp(messages, case, containment_log(case))
            with self.assertRaises(ValueError):
                validate_containment_qmp(containment_qmp("irq-pf"), case, containment_log(case))
        case = "irq-uart-exhaustion"
        self.manifest["case"] = case
        self.set_artifact("serial.log", containment_log(case))
        self.set_artifact("registers.log", REGISTERS)
        self.set_artifact("qmp.json", json.dumps(containment_qmp(case, REGISTERS)))
        self.write_manifest()
        self.assertEqual(inspect(self.source, "containment")[0], case)
        validate_containment_qmp(containment_qmp(case, REGISTERS.replace("\n", "\r\n")),
                                 case, containment_log(case), REGISTERS)
        for old, new in [("HLT=1", "HLT=0"), ("RIP=0000000000400002", "RIP=0000000000400003"),
                         ("RCX=0000000000000000", "RCX=0000000000000001")]:
            bad = REGISTERS.replace(old, new)
            # Update both hashed artifacts so hashing cannot substitute for proof replay.
            self.set_artifact("registers.log", bad)
            self.set_artifact("qmp.json", json.dumps(containment_qmp(case, bad)))
            self.write_manifest()
            with self.assertRaises(ValueError):
                inspect(self.source, "containment")
        with self.assertRaises(ValueError):
            validate_containment_qmp(containment_qmp(case, REGISTERS), case,
                                     containment_log(case), REGISTERS + "changed")

    def test_transition_replay_requires_observed_halt_then_nmi_then_live_status(self):
        case = "ist-release-unowned"
        registers = "HLT=1 RIP=0000000000400002\n"
        monitor = {"execute": "human-monitor-command", "arguments": {"command-line": "info registers"}}
        commands = [({"execute": "query-kvm"}, {"enabled": False, "present": False}),
                    (monitor, registers), ({"execute": "inject-nmi"}, {}),
                    ({"execute": "query-status"}, {"status": "running", "running": True})]
        transcript = []
        for request, response in commands:
            transcript += [{"request": {"execute": "qmp_capabilities"}}, {"response": {"return": {}}},
                           {"request": request}, {"response": {"return": response}}]
        self.manifest["case"] = case
        self.set_artifact("serial.log", containment_log(case))
        self.set_artifact("registers.log", registers)
        self.set_artifact("qmp.json", json.dumps(transcript))
        self.write_manifest()
        self.assertEqual(inspect(self.source, "entry")[0], case)
        for bad in (transcript[:8] + transcript[12:], transcript[:-4],
                    transcript[:8] + transcript[8:12] * 2 + transcript[12:]):
            with self.assertRaises(ValueError):
                validate_containment_qmp(bad, case, containment_log(case), registers)
        for old, new in [("HLT=1", "HLT=0"), ("RIP=0000000000400002", "RIP=0000000000400003")]:
            bad_registers = registers.replace(old, new)
            bad_transcript = json.loads(json.dumps(transcript).replace(old, new))
            with self.assertRaises(ValueError):
                validate_containment_qmp(bad_transcript, case, containment_log(case), bad_registers)

    def test_cancellation_is_retained_and_replayed(self):
        del self.manifest["case"]
        self.set_artifact("serial.log", cancellation_log())
        self.write_manifest()
        destination = self.root / "retained"
        retain(self.source, destination, "cancellation")
        self.assertEqual(inspect(destination / "cancellation/cancellation", "cancellation")[0], "cancellation")
        self.set_artifact("serial.log", cancellation_log().replace("delivered=18", "delivered=0"))
        self.write_manifest()
        with self.assertRaises(ValueError):
            inspect(self.source, "cancellation")

    def test_new_context_device_budget_and_table_proofs_replay_after_retention(self):
        from test_irq_context_harness import good as context_log
        from test_irq_device_harness import good as device_log
        from test_irq_budget_harness import good as budget_log
        from test_arch_table_access_harness import valid_log as table_log
        from test_irq_budget import CASES as budgets
        from test_syscall_budget import CASES as syscall_budgets
        from test_syscall_budget_harness import good as syscall_log
        from test_arch_table_access import CASES as tables
        campaigns = [("context", "context", context_log()),
                     ("device", "device", device_log()),
                     ("device-dynamic", "device", device_log()),
                     ("retirement", "cancellation", cancellation_log()),
                     *[("budget", case, budget_log(case)) for case in budgets],
                     *[("syscall-budget", case, syscall_log(case)) for case in syscall_budgets],
                     *[("tables", case, table_log(case)) for case in tables]]
        for family, case, serial in campaigns:
            with self.subTest(family=family, case=case):
                self.manifest["case"] = case
                self.set_artifact("serial.log", serial)
                self.write_manifest()
                destination = self.root / "new-proofs"
                retain(self.source, destination, family)
                self.assertEqual(inspect(destination / family / case, family)[0], case)
                self.set_artifact("serial.log", serial + "continued\n")
                self.write_manifest()
                with self.assertRaises(ValueError):
                    inspect(self.source, family)

    def test_dynamic_qualification_rejects_hashed_legacy_ownership_proof(self):
        from test_irq_device_harness import good as device_log
        from test_irq_device import RESULT, LEGACY_RESULT, RETIREMENT
        self.manifest["case"] = "device"
        serial = device_log().replace(RETIREMENT + "\n", "").replace(RESULT, LEGACY_RESULT)
        self.set_artifact("serial.log", serial)
        self.write_manifest()
        self.assertEqual(inspect(self.source, "device")[0], "device")
        with self.assertRaises(ValueError):
            inspect(self.source, "device-dynamic")

    def test_allocator_delay_replays_keyboard_injection_and_live_status(self):
        self.manifest["case"] = "irq-deferred"
        self.set_artifact("serial.log", memory_log("irq-deferred"))
        path = self.source / "qmp.json"
        messages = json.loads(path.read_text())
        messages.insert(-1, {"return": {}, "id": KEY_ID})
        self.set_artifact("qmp.json", json.dumps(messages))
        self.write_manifest()
        self.assertEqual(inspect(self.source, "memory")[0], "irq-deferred")
        messages.pop(-2)
        self.set_artifact("qmp.json", json.dumps(messages))
        self.write_manifest()
        with self.assertRaises(ValueError):
            inspect(self.source, "memory")


if __name__ == "__main__":
    unittest.main()
