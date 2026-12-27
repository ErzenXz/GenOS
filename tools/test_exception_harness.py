"""Host-only regression tests for the fault probe's fail-closed evidence parser."""
import unittest
import hashlib
import json

from test_exception_entry import (FEATURE_PROFILES, MAPPING_PROTECTIONS, SHARED_ACCESS, SHARED_PROOF, USER_READY, boot, instruction, apply_cpu_variant, cpu_variant, patch_fixture,
                                  protection_cases, replace_once, run_profile_boots, validate_log, require_clean_source)
from unittest.mock import MagicMock, patch
from pathlib import Path
from tempfile import TemporaryDirectory


def valid_log(mode="user", vector=6, error=0, cr2=0):
    cpl, cs, ss = (3, 0x33, 0x2b) if mode == "user" else (0, 8, 0x10)
    frame = (f"EXCEPTION_FRAME vector={vector} cpl={cpl} error=0x{error:x}"
             f" rip=0x400000 cs=0x{cs:x} rflags=0x202 rsp=0x500000"
             f" ss=0x{ss:x} cr2=0x{cr2:x}")
    lines = ["EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated", frame]
    if mode == "user":
        lines += [f"USER_FAULT_TERMINATED pid=1 vector={vector} error=0x{error:x} rip=0x400000 cr2=0x{cr2:x}", *USER_READY]
    else:
        lines.insert(1, "KERNEL_EXCEPTION_PROBE_ARMED")
        lines += ["EXCEPTION_FATAL_HALT"]
    return "\n".join(lines) + "\n"


class EvidenceTests(unittest.TestCase):
    def run_startup_boot(self, responses, *, polls=None):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            process = MagicMock()
            process.poll.side_effect = polls
            process.poll.return_value = None

            def spawn(args, **kwargs):
                channel = Path(args[args.index('-qmp') + 1].split(',')[0][5:])
                channel.touch()  # QEMU has bound the path, but may not listen yet.
                (root / 'serial.log').write_text(valid_log('kernel'))
                return process

            with patch('test_exception_entry.load_profile', return_value={'boot_drive': 'test'}), \
                    patch('test_exception_entry.qemu_args', return_value=['qemu', '-cpu', 'test']), \
                    patch('test_exception_entry.firmware_path', return_value=root / 'firmware'), \
                    patch('test_exception_entry.subprocess.Popen', side_effect=spawn), \
                    patch('test_exception_entry.cpu_backend.qmp_command', side_effect=responses) as qmp, \
                    patch('test_exception_entry.time.monotonic', side_effect=range(100)), \
                    patch('test_exception_entry.time.sleep'):
                try:
                    boot(root, root, 'kernel', 'ud', 5)
                finally:
                    process.terminate.assert_called_once()
                    process.wait.assert_called_once_with(timeout=5)
                    self.assertTrue((root / 'qmp.json').is_file())
                    self.startup_requests = [call.args[1]['execute'] for call in qmp.call_args_list]

    def test_startup_socket_not_listening_retries_without_bypassing_live_checks(self):
        self.run_startup_boot([ConnectionRefusedError(), FileNotFoundError(),
                               {'enabled': False}, {'running': True}])
        self.assertEqual(self.startup_requests, ['query-kvm'] * 3 + ['query-status'])

    def test_startup_socket_refusal_keeps_deadline_and_requires_live_accelerator(self):
        with self.assertRaisesRegex(TimeoutError, 'within 5s'):
            self.run_startup_boot(ConnectionRefusedError())
        self.assertEqual(self.startup_requests, ['query-kvm'] * 4)
        for responses, polls, error in (
                ([ConnectionRefusedError()], [None, 1], 'QEMU exited unexpectedly'),
                ([{'enabled': True}], None, 'requested tcg'),
                ([RuntimeError('malformed QMP')], None, 'malformed QMP'),
                ([PermissionError('denied')], None, 'denied'),
                ([{'enabled': False}, ConnectionRefusedError()], None, None),
                ([{'enabled': False}, {'running': False}], None, 'reset/exited')):
            with self.subTest(responses=responses):
                if error is None:
                    with self.assertRaises(ConnectionRefusedError):
                        self.run_startup_boot(responses, polls=polls)
                else:
                    with self.assertRaisesRegex((RuntimeError, PermissionError), error):
                        self.run_startup_boot(responses, polls=polls)

    def test_profile_boots_reuse_identity_and_retain_failures_without_stopping_matrix(self):
        for matrix in (False, True):
            with self.subTest(matrix=matrix), TemporaryDirectory() as temporary:
                root = Path(temporary)
                evidence = root / "evidence"
                evidence.mkdir()
                profiles = list(FEATURE_PROFILES) if matrix else ["smap"]
                manifest = {"feature_profile": "all" if matrix else "smap",
                            "mode": "user", "fault": "nx-heap", "status": "incomplete",
                            "commit": "source-commit", "fixture_sha256": "fixture-hash",
                            "image_sha256": "shared-image-hash", "source_clean": True}
                environment = {"reference_profile": "reference",
                               "execution_profile": "reference", "cpu_model": cpu_variant("both"),
                               "reference_environment_match": False,
                               "reference_mismatches": ["firmware_sha256"]}
                calls = []
                def fake_boot(source, directory, mode, fault, timeout, *, backend, feature_profile):
                    self.assertEqual((source, mode, fault, timeout, backend),
                                     (root, "user", "nx-heap", 123, "tcg"))
                    calls.append(feature_profile)
                    for name in ("serial.log", "qemu.log", "qmp.json", "qemu-command.json"):
                        (directory / name).write_text(f"{feature_profile}:{name}\n")
                    if feature_profile == "smep":
                        raise TimeoutError("deliberate middle-profile failure")
                with patch("test_exception_entry.boot", side_effect=fake_boot), \
                        patch("test_exception_entry.subprocess.run", side_effect=AssertionError("unexpected build")):
                    if matrix:
                        with self.assertRaisesRegex(RuntimeError, "smep"):
                            run_profile_boots(root, evidence, manifest, profiles, environment, 123, "tcg")
                    else:
                        run_profile_boots(root, evidence, manifest, profiles, environment, 123, "tcg")
                self.assertEqual(calls, profiles)
                self.assertEqual(environment["reference_mismatches"], ["firmware_sha256"])
                for profile in profiles:
                    directory = evidence / profile if matrix else evidence
                    case = json.loads((directory / "manifest.json").read_text()) if matrix else manifest
                    self.assertEqual(case["feature_profile"], profile)
                    self.assertEqual(case["status"], "failed" if profile == "smep" else "passed")
                    self.assertEqual(case["cpu_model"], cpu_variant(profile))
                    self.assertEqual(case["execution_profile"], "reference" if profile == "both"
                                     else f"reference-protection-{profile}")
                    self.assertEqual(case["reference_mismatches"], ["firmware_sha256"] if profile == "both"
                                     else ["firmware_sha256", "cpu_variant"])
                    for key in ("commit", "fixture_sha256", "image_sha256", "source_clean"):
                        self.assertEqual(case[key], manifest[key])
                    for name in ("serial.log", "qemu.log", "qmp.json", "qemu-command.json"):
                        self.assertEqual(case[name + "_sha256"], hashlib.sha256((directory / name).read_bytes()).hexdigest())
                    if matrix:
                        self.assertEqual(case["build_evidence"], "..")
                    else:
                        self.assertFalse((evidence / profile).exists())
                if matrix:
                    self.assertIn("TimeoutError", json.loads((evidence / "smep/manifest.json").read_text())["failure"])
                    self.assertEqual(manifest["profiles"], profiles)

    def test_variant_manifest_records_actual_execution_and_preserves_mismatches(self):
        for profile in FEATURE_PROFILES:
            for existing in ([], ["firmware_sha256"]):
                manifest = {"reference_profile": "genos-q35-tcg-v4",
                            "execution_profile": "genos-q35-tcg-v4",
                            "cpu_model": cpu_variant("both"),
                            "reference_environment_match": not existing,
                            "reference_mismatches": list(existing)}
                apply_cpu_variant(manifest, profile)
                self.assertEqual(manifest["cpu_model"], cpu_variant(profile))
                self.assertEqual(manifest["execution_profile"], "genos-q35-tcg-v4" if profile == "both"
                                 else f"genos-q35-tcg-v4-protection-{profile}")
                self.assertEqual(manifest["reference_mismatches"], existing if profile == "both"
                                 else [*existing, "cpu_variant"])
                self.assertEqual(manifest["reference_environment_match"], profile == "both" and not existing)

    def test_heap_fixtures_preserve_production_checks_and_linker_budget(self):
        checks = ("(6..=48).contains(&switches)\n"
                  "(1..=16).contains(&faulting.preemptions)\n"
                  "faulting.completion_order == 1\n"
                  "faulting.yields == 0\n"
                  "(1..=16).contains(&process.preemptions)\n"
                  "process.completion_order > faulting.completion_order\n")
        launch = "let faulting = require_process(build_process(1, TOKEN_FAULT, elf_bytes));\n"
        original = ("if !xstate_probe::run() {\n}\n" + launch +
                    "const FAULT_EXIT_CODE: u8 = 128 + 14;\n"
                    "faulting.fault_vector == 14\n"
                    "faulting.fault_error == 0x6\n"
                    "faulting.fault_address == paging::USER_STACK_GUARD\n" + checks)
        for fault, error in [("nx-heap", "21"), ("heap-unmapped", "6")]:
            with self.subTest(fault=fault), TemporaryDirectory() as temporary:
                root = Path(temporary)
                init = root / "userspace/init/src/main.rs"
                kernel = root / "kernel/src/userspace.rs"
                linker = root / "userspace/init/linker.ld"
                init.parent.mkdir(parents=True)
                kernel.parent.mkdir(parents=True)
                init.write_text("while unsafe { read_volatile(addr_of!(PROCESS_DATA.header.preemptions)) } == 0 {\n}\n"
                                "core::arch::asm!(\"mov qword ptr [{address}], {value}\", address = in(reg) runtime::STACK_GUARD, value = in(reg) token, options(nostack, preserves_flags));\n")
                kernel.write_text(original)
                linker.write_text('ASSERT(SIZEOF(.text) <= 4096, "init text budget");\n')
                cargo = root / "Cargo.toml"
                cargo.write_text('[profile.userspace.package.genos-shell]\nopt-level = "z"\n')
                fixture = patch_fixture(root, "user", fault)
                self.assertIn('[profile.userspace.package.genos-init]\nopt-level = "z"', cargo.read_text())
                self.assertEqual(linker.read_text(), 'ASSERT(SIZEOF(.text) <= 4096, "init text budget");\n')
                self.assertNotIn("linker.ld", fixture)
                self.assertIn("if matches!(token >> TOKEN_MODE_SHIFT, 1 | 2) { 8 } else { 1 }", init.read_text())
                expected = original.replace("if !xstate_probe::run() {", "if false /* isolated exception fixture */ {")
                expected = expected.replace("faulting.fault_error == 0x6", f"faulting.fault_error == {error}")
                expected = expected.replace("faulting.fault_address == paging::USER_STACK_GUARD",
                                            "faulting.fault_address == kernel::user_heap::BASE")
                # Heap calls need an explicit grant; only the faulting process gains it.
                expected = expected.replace(launch, launch.replace("let ", "let mut ", 1)
                                            + "    faulting.profile = kernel::sandbox::Profile::Output;\n")
                self.assertEqual(kernel.read_text(), expected)

    def test_physical_alias_faults_cannot_pass_without_sealing_or_exact_target(self):
        marker = "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx\n"
        for fault, error in [("alias-rx", 3), ("alias-ro", 3), ("direct-nx", 0x11)]:
            log = ("CPU_PROTECTIONS_READY nx=1 wp=1 smep=1 smap=1\nIDT_READONLY_READY\n"
                   + marker + "CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true\n"
                   + "CPU_PROTECTION_PROBE_TARGET address=0x7000\n"
                   + valid_log("kernel", 14, error, 0x7000))
            validate_log(log, "kernel", fault)
            for bad in (log.replace(marker, ""), log + marker,
                        log.replace(marker, "") + marker,
                        log.replace(marker, "forged " + marker),
                        log.replace("cr2=0x7000", "cr2=0x8000"),
                        log.replace(f"error=0x{error:x}", "error=0x2")):
                with self.subTest(fault=fault), self.assertRaises(ValueError):
                    validate_log(bad, "kernel", fault)

    def test_new_user_mapping_faults_retain_exact_address_and_cleanup(self):
        cases = [("nx-heap", 0x15, 0x400000010000),
                 ("heap-unmapped", 6, 0x400000010000),
                 ("user-text-write", 7, 0x400000001000),
                 ("user-guard", 6, 0x40000000b000)]
        for profile, (smep, smap) in FEATURE_PROFILES.items():
            for fault, error, address in cases:
                log = (f"CPU_PROTECTIONS_READY nx=1 wp=1 smep={smep} smap={smap}\n"
                       "IDT_READONLY_READY\n" + valid_log("user", 14, error, address))
                with self.subTest(profile=profile, fault=fault):
                    validate_log(log, "user", fault, profile)
                    for changed in (log.replace(f"cr2=0x{address:x}", "cr2=0x9000"),
                                    log.replace(f"error=0x{error:x}", "error=0x0"),
                                    log.replace("USER_RECLAIM_OK\n", ""),
                                    log + "USER_RECLAIM_OK\n"):
                        with self.assertRaises(ValueError):
                            validate_log(changed, "user", fault, profile)

    def test_protection_denials_require_exact_proof_before_target(self):
        cases = [("failed-protect", 3, "CPU_PROTECTION_CHANGE_DENIED unchanged=true\n"),
                 ("alias-rx", 3, "CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true\n"),
                 ("alias-ro", 3, "CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true\n"),
                 ("direct-nx", 0x11, "CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true\n")]
        target = "CPU_PROTECTION_PROBE_TARGET address=0x7000\n"
        for fault, error, marker in cases:
            log = ("CPU_PROTECTIONS_READY nx=1 wp=1 smep=1 smap=1\n"
                   "IDT_READONLY_READY\n"
                   "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx\n"
                   + marker + target + valid_log("kernel", 14, error, 0x7000))
            validate_log(log, "kernel", fault)
            for changed in (log.replace(marker, ""), log + marker,
                            log.replace(marker, "forged " + marker),
                            log.replace(marker, "") + marker,
                            log.replace(marker + target, target + marker),
                            log.replace(marker, marker.replace("true", "false")),
                            log.replace("unchanged=true", "unchanged=false"),
                            log.replace("cr2=0x7000", "cr2=0x8000"),
                            log.replace(f"error=0x{error:x}", "error=0x2")):
                with self.subTest(fault=fault), self.assertRaises(ValueError):
                    validate_log(changed, "kernel", fault)
            for field in ("wx", "foreign"):
                if f"{field}=true" in marker:
                    with self.subTest(fault=fault, field=field), self.assertRaises(ValueError):
                        validate_log(log.replace(f"{field}=true", f"{field}=false"), "kernel", fault)

    def test_feature_profiles_require_exact_readback_and_applicable_probes(self):
        for profile, (smep, smap) in FEATURE_PROFILES.items():
            expected = f"CPU_PROTECTIONS_READY nx=1 wp=1 smep={smep} smap={smap}\n"
            log = expected + "IDT_READONLY_READY\n" + valid_log("user", 14, 0x15, 0x400000002000)
            validate_log(log, "user", "nx-data", profile)
            self.assertEqual(cpu_variant(profile),
                             f'qemu64-v1,smep={"on" if smep else "off"},smap={"on" if smap else "off"}')
            faults = {case[1] for case in protection_cases(profile)}
            self.assertEqual("smep" in faults, bool(smep))
            self.assertEqual("smap" in faults, bool(smap))
            self.assertTrue({"nx-heap", "heap-unmapped", "user-text-write", "user-guard",
                             "failed-protect", "alias-rx", "alias-ro", "direct-nx"} <= faults)
            for changed in (log.replace(expected, ""), log + expected,
                            log.replace(expected, "forged " + expected),
                            log.replace(expected, "") + expected,
                            log.replace(expected, expected.replace(f"smep={smep}", f"smep={1-smep}")),
                            log.replace(expected, expected.replace(f"smap={smap}", f"smap={1-smap}"))):
                with self.subTest(profile=profile), self.assertRaises(ValueError):
                    validate_log(changed, "user", "nx-data", profile)
            for fault, enabled, error in [("smep", smep, 0x11), ("smap", smap, 1)]:
                if not enabled:
                    unavailable = (expected + "IDT_READONLY_READY\n"
                                   "CPU_PROTECTION_PROBE_TARGET address=0x400000001000\n"
                                   + valid_log("kernel", 14, error, 0x400000001000))
                    with self.assertRaises(ValueError):
                        validate_log(unavailable, "kernel", fault, profile)

    def test_mapping_family_faults_require_provenance_permissions_and_sealing(self):
        for profile, (smep, smap) in FEATURE_PROFILES.items():
            for fault in MAPPING_PROTECTIONS:
                guard = fault.startswith("guard-")
                address = 0xfee00000 if fault == "apic-nx" else 0x200000 if fault == "huge-nx" else 0x7000
                end = address + ((1 << 21) if fault == "huge-nx" else 4096)
                page = 0 if guard else 1 << 21 if fault == "huge-nx" else 4096
                flags = 0 if guard else (1 << 63 | (1 if fault.startswith("rodata-") or fault == "idt-nx" else 3))
                error = 2 if guard else 3 if fault == "rodata-write" else 0x11
                seal = "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx\n"
                region = f"CPU_MAPPING_REGION family={fault} start=0x{address:x} end=0x{end:x} page_bytes=0x{page:x} flags=0x{flags:x}\n"
                target = f"CPU_PROTECTION_PROBE_TARGET address=0x{address:x}\n"
                walk = "PAGING_READY root=0x1000 tables=4\n"
                for level in range(4, 0, -1):
                    shift = 12 + 9 * (level - 1)
                    table = (5 - level) * 4096
                    leaf = level == (2 if fault == "huge-nx" else 1)
                    entry = 0 if guard and leaf else ((address | flags | (128 if page > 4096 else 0)) if leaf else table + 4096 | 3)
                    walk += f"CPU_MAPPING_WALK level=0x{level:x} table=0x{table:x} slot=0x{(address >> shift) & 511:x} entry=0x{entry:x}\n"
                    if leaf:
                        break
                log = (f"CPU_PROTECTIONS_READY nx=1 wp=1 smep={smep} smap={smap}\nIDT_READONLY_READY\n"
                       + seal + walk + region + target + valid_log("kernel", 14, error, address))
                with self.subTest(profile=profile, fault=fault):
                    validate_log(log, "kernel", fault, profile)
                    for bad in (log.replace(region, ""), log + region,
                                log.replace(region, "forged " + region),
                                log.replace(region, region.replace(f"family={fault}", "family=other")),
                                log.replace(region, region.replace(f"start=0x{address:x}", f"start=0x{end:x}")),
                                log.replace(region, region.replace(f"flags=0x{flags:x}", "flags=0x5")),
                                log.replace(region + target, target + region),
                                log.replace(seal, ""),
                                log.replace("table=0x1000", "table=0x9000"),
                                log.replace("level=0x4", "level=0x3"),
                                log.replace(walk, ""), log + walk,
                                log.replace(f"error=0x{error:x}", "error=0x0")):
                        with self.assertRaises(ValueError):
                            validate_log(bad, "kernel", fault, profile)
                    if fault == "huge-nx":
                        for bad in (log.replace("start=0x200000", "start=0x1fffff"),
                                    log.replace("end=0x400000", "end=0x3fffff"),
                                    log.replace(f"entry=0x{entry:x}", f"entry=0x{entry ^ (1 << 21):x}")):
                            with self.assertRaises(ValueError):
                                validate_log(bad, "kernel", fault, profile)
                    body = instruction(fault, "kernel")
                    self.assertIn(f'cpu_probe_region("{fault}", target, ', body)
                    self.assertNotIn("protect_kernel_page", body)
                    self.assertNotIn("map_user_page", body)

    def test_shared_profile_success_requires_real_probe_cleanup_and_no_fault(self):
        for profile, (smep, smap) in FEATURE_PROFILES.items():
            lines = [f"CPU_PROTECTIONS_READY nx=1 wp=1 smep={smep} smap={smap}",
                     "KERNEL_STACK_GUARDS_READY stacks=7 guards=14 bytes=4096",
                     "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated", "IDT_READONLY_READY",
                     "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx",
                     "KERNEL_EXCEPTION_PROBE_ARMED", SHARED_PROOF, "CPU_SHARED_ACCESS_COMPLETE"]
            log = "\n".join(lines) + "\n"
            validate_log(log, "kernel", SHARED_ACCESS, profile)
            self.assertIn("run_shared_mapping_probe()", instruction(SHARED_ACCESS, "kernel"))
            for line in lines:
                for bad in (log.replace(line + "\n", ""), log + line + "\n",
                            log.replace(line, "forged " + line)):
                    with self.assertRaises(ValueError):
                        validate_log(bad, "kernel", SHARED_ACCESS, profile)
            for suffix in ("EXCEPTION_FRAME broken", "GENOS_READY", "KERNEL_EXCEPTION_PROBE_RETURNED"):
                with self.assertRaises(ValueError):
                    validate_log(log + suffix + "\n", "kernel", SHARED_ACCESS, profile)

    def test_dirty_source_cannot_be_attributed_to_head(self):
        with patch("test_exception_entry.command_output", return_value=" M kernel/src/interrupts.rs"):
            with self.assertRaises(ValueError):
                require_clean_source(Path("."))
        with patch("test_exception_entry.command_output", side_effect=["", "exact-commit"]):
            self.assertEqual(require_clean_source(Path(".")), "exact-commit")
    def test_all_twelve_fault_identities_are_validated(self):
        for mode in ("user", "kernel"):
            for fault, vector in (("de", 0), ("ud", 6), ("gp", 13), ("pf", 14), ("mf", 16), ("xm", 19)):
                error = (6 if mode == "user" else 2) if fault == "pf" else 0
                if mode == "kernel" and fault == "gp":
                    error = 0x38
                validate_log(valid_log(mode, vector, error, 0x7000 if fault == "pf" else 0),
                             mode, fault)

    def test_protection_faults_require_exact_permission_bits_and_enabled_features(self):
        for fault, mode, error in [("nx-data", "user", 0x15), ("nx-stack", "user", 0x15),
                                   ("wp", "kernel", 3), ("kernel-text", "kernel", 3),
                                   ("smep", "kernel", 0x11), ("smap", "kernel", 1)]:
            address = {"nx-data": 0x400000002000, "nx-stack": 0x40000000c000,
                       "smep": 0x400000001000, "smap": 0x400000001000}.get(fault, 0x7000)
            target = f"CPU_PROTECTION_PROBE_TARGET address=0x{address:x}\n" if mode == "kernel" else ""
            log = ("CPU_PROTECTIONS_READY nx=1 wp=1 smep=1 smap=1\nIDT_READONLY_READY\n"
                   + target + valid_log(mode, 14, error, address))
            validate_log(log, mode, fault)
            with self.assertRaises(ValueError):
                validate_log(log.replace("smep=1", "smep=0"), mode, fault)
            with self.assertRaises(ValueError):
                validate_log(log.replace(f"error=0x{error:x}", "error=0x0"), mode, fault)
            with self.assertRaises(ValueError):
                validate_log(log.replace(f"cr2=0x{address:x}", "cr2=0x9000"), mode, fault)

    def test_missing_evidence_cannot_pass(self):
        log = valid_log()
        for line in log.splitlines():
            with self.subTest(line=line), self.assertRaises(ValueError):
                validate_log(log.replace(line + "\n", ""), "user", "ud")

    def test_wrong_vector_privilege_or_duplicate_fault_cannot_pass(self):
        log = valid_log()
        for changed in (log.replace("vector=6", "vector=13"),
                        log.replace("cpl=3", "cpl=0"),
                        log.replace("cs=0x33", "cs=0x8"),
                        log.replace("rsp=0x500000", "rsp=0x0"),
                        log.replace("error=0x0", "error=0x38"), log + log):
            with self.assertRaises(ValueError):
                validate_log(changed, "user", "ud")

    def test_kernel_recovery_or_a_returned_probe_is_not_a_halt(self):
        for extra in ("GENOS_READY", "KERNEL_EXCEPTION_PROBE_RETURNED", "EXCEPTION_FATAL_HALT"):
            with self.assertRaises(ValueError):
                validate_log(valid_log("kernel") + extra + "\n", "kernel", "ud")

    def test_duplicate_wrong_phase_and_forged_fault_identity_cannot_pass(self):
        for mode in ("user", "kernel"):
            log = valid_log(mode)
            lines = log.splitlines()
            for line in lines:
                with self.subTest(mode=mode, duplicate=line), self.assertRaises(ValueError):
                    validate_log(log + line + "\n", mode, "ud")
            with self.assertRaises(ValueError):
                validate_log("\n".join(reversed(lines)) + "\n", mode, "ud")
        with self.assertRaises(ValueError):
            validate_log(valid_log().replace("error=0x0 rip=0x400000 cr2=", "error=0x1 rip=0x400000 cr2="), "user", "ud")

    def test_fixture_requires_exactly_one_anchor(self):
        self.assertEqual(replace_once("before", "before", "after"), "after")
        for text in ("", "before before"):
            with self.assertRaises(ValueError):
                replace_once(text, "before", "after")

    def test_user_fixture_only_changes_probe_and_expected_result(self):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            init = root / "userspace/init/src/main.rs"
            kernel = root / "kernel/src/userspace.rs"
            init.parent.mkdir(parents=True)
            kernel.parent.mkdir(parents=True)
            init.write_text("core::arch::asm!(\"mov qword ptr [{address}], {value}\", address = in(reg) runtime::STACK_GUARD, value = in(reg) token, options(nostack, preserves_flags));\n")
            kernel.write_text("if !xstate_probe::run() {\n}\nconst FAULT_EXIT_CODE: u8 = 128 + 14;\n"
                              "faulting.fault_vector == 14\n"
                              "faulting.fault_error == 0x6\n"
                              "faulting.fault_address == paging::USER_STACK_GUARD\n")
            patch = patch_fixture(root, "user", "de")
            self.assertIn('"div rax"', init.read_text())
            self.assertIn("faulting.fault_vector == 0", kernel.read_text())
            self.assertNotIn("interrupts.rs", patch)
            self.assertNotIn("terminate_process_fault", patch)
            self.assertIn("isolated exception fixture", kernel.read_text())


if __name__ == "__main__":
    unittest.main()
