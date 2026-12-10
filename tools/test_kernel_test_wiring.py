"""Reject orphaned kernel test files that no longer compile with production modules."""

from pathlib import Path
import re
import subprocess
import unittest


ROOT = Path(__file__).resolve().parents[1]
CASES = {
    "kernel/src/scoped_state_tests.rs": "scoped_state_tests",
    "kernel/src/cpu_local_tests.rs": "cpu_local::tests",
    "kernel/src/device_reset_schedule_tests.rs": "network_device_under_test::reset_schedule_tests",
    "kernel/src/exception/tests.rs": "exception::tests",
    "kernel/src/file_tool_command_tests.rs": "file_tool_command::tests",
    "kernel/src/file_tools_tests.rs": "file_tools::tests",
    "kernel/src/growth_provider_tests.rs": "growth_provider::tests",
    "kernel/src/ipv6_tests.rs": "ipv6::tests",
    "kernel/src/ipv6_neighbor_tests.rs": "ipv6::tests::neighbor_tests",
    "kernel/src/irq_schedule_tests.rs": "irq_schedule_tests",
    "kernel/src/jobs_tests.rs": "jobs::tests",
    "kernel/src/native_spawn_tests.rs": "native_spawn::tests",
    "kernel/src/network_ipv6_tests.rs": "network_transport::network::ipv6_tests",
    "kernel/src/network_active_tests.rs": "network_transport::network::active_tests",
    "kernel/src/network_tests.rs": "network_transport::network::tests",
    "kernel/src/network_close_tests.rs": "network_transport::network::close_tests",
    "kernel/src/network_timing_tests.rs": "network_transport::network::timing_tests",
    "kernel/src/network_reassembly_tests.rs": "network_transport::network::tests::reassembly",
    "kernel/src/network_fairness_tests.rs": "network_transport::network::tests::fairness",
    "kernel/src/network_flight_tests.rs": "network_transport::network::tests::flights",
    "kernel/src/network_owner_schedule_tests.rs": "network_transport::network::tests::owner_schedule",
    "kernel/src/network_persist_tests.rs": "network_transport::network::tests::persist",
    "kernel/src/network_option_tests.rs": "network_transport::network::tests::option",
    "kernel/src/network_schedule_tests.rs": "network_transport::network::schedule_tests",
    "kernel/src/ownership_schedule_tests.rs": "ownership_schedule_tests",
    "kernel/src/recovery_console_tests.rs": "recovery_console::tests",
    "kernel/src/recovery_schedule_tests.rs": "storage_under_test::commit_tests::cross_subsystem_schedules",
    "kernel/src/storage_tests.rs": "storage_under_test::commit_tests",
    "kernel/src/storage_schedule_tests.rs": "storage_under_test::commit_tests::schedules",
    "kernel/src/storage_recovery_tests.rs": "storage_under_test::commit_tests::recovery",
    "kernel/src/storage_device_tests.rs": "storage_device::tests",
    "kernel/src/virtio_pci_tests.rs": "virtio_pci::tests",
}


def required_names() -> set[str]:
    names = set()
    for path, module in CASES.items():
        source = (ROOT / path).read_text()
        functions = re.findall(r"#\[test\]\s*fn\s+(\w+)\s*\(", source)
        if not functions:
            raise ValueError(f"no executable tests in {path}")
        names.update(f"{module}::{name}: test" for name in functions)
    return names


def missing_from(listing: str) -> set[str]:
    return required_names() - set(listing.splitlines())


class KernelTestWiringTests(unittest.TestCase):
    def test_all_standalone_cases_compile_from_production_modules(self):
        discovered = {
            path.relative_to(ROOT).as_posix()
            for path in (ROOT / "kernel/src").rglob("*test*.rs")
            if "#[test]" in path.read_text()
        }
        self.assertEqual(discovered, set(CASES))
        result = subprocess.run(["cargo", "test", "-p", "kernel", "--lib",
                                 "--features", "growth-provider", "--", "--list"],
                                cwd=ROOT, capture_output=True, text=True, check=True,
                                timeout=120)
        self.assertGreaterEqual(len(required_names()), 48)
        self.assertEqual(missing_from(result.stdout), set())

    def test_a_detached_test_function_is_detected(self):
        name = next(iter(required_names()))
        self.assertIn(name, missing_from("not_that_function: test\n"))


if __name__ == "__main__":
    unittest.main()
