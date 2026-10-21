import unittest
from pathlib import Path

import check_kernel_dependencies as dependency


class KernelDependencyTests(unittest.TestCase):
    def test_current_production_modules_have_no_forbidden_dependency(self):
        self.assertEqual(dependency.scan(), [])

    def test_storage_cannot_import_presentation_even_through_a_group(self):
        path = Path("kernel/src/vfs.rs")
        self.assertTrue(dependency.violations(path, "use kernel::{display::{FixedText}};"))
        self.assertTrue(dependency.violations(path, "crate::shell::run_terminal();"))

    def test_renderer_cannot_gain_mutable_or_direct_authority(self):
        path = Path("kernel/src/display/manager.rs")
        self.assertTrue(dependency.violations(path, "use crate::storage::PersistentFs;"))
        self.assertTrue(dependency.violations(path, "fn draw(vfs: &mut RamVfs) {}"))
        self.assertEqual(dependency.violations(path, "fn draw(vfs: &RamVfs) {}"), [])

    def test_process_handles_cannot_gain_coordinator_authority(self):
        path = Path("kernel/src/process_handle.rs")
        for source in [
            "use crate::userspace::ProcessManager;",
            "use crate::{paging::{AddressSpace}, capability::HandleTable};",
            "use crate::{memory as allocator, scheduler};",
            "kernel::network::poll();",
            "fn allocate(manager: &mut ProcessManager) {}",
            "use crate::syscall;",
            "crate::display::draw();",
        ]:
            with self.subTest(source=source):
                self.assertTrue(dependency.violations(path, source))
        self.assertEqual(dependency.violations(path, "use crate::capability::HandleTable;"), [])
        self.assertEqual(dependency.violations(path, "use genos_abi::USER_PROCESS_HANDLE_CAPACITY;"), [])

    def test_file_handles_cannot_gain_coordinator_authority(self):
        path = Path("kernel/src/file_handle.rs")
        for source in [
            "use crate::userspace::ProcessManager;",
            "use crate::{paging as mapper, memory};",
            "use crate::{syscall, vfs::RamVfs};",
            "crate::display::draw();",
            "fn complete(manager: &mut ProcessManager) {}",
        ]:
            with self.subTest(source=source):
                self.assertTrue(dependency.violations(path, source))
        for source in [
            "use crate::{file_snapshot::FileSnapshots, capability::HandleTable};",
            "use crate::{path_policy::paths_equal, console_text::FixedText};",
        ]:
            self.assertEqual(dependency.violations(path, source), [])

    def test_image_construction_cannot_publish_slots_or_registry_authority(self):
        path = Path("kernel/src/userspace_image.rs")
        for source in ["use super::*;", "use super::{ProcessManager};",
                       "use crate::{network as transport, paging};",
                       "fn build(registry: &mut HandleTable<20>) {}"]:
            with self.subTest(source=source):
                self.assertTrue(dependency.violations(path, source))
        self.assertEqual(dependency.violations(path, "use crate::{memory, paging};"), [])

    def test_copy_adapter_cannot_acquire_coordinator_or_mapping_authority(self):
        path = Path("kernel/src/userspace_copy.rs")
        for source in ["use crate::{runtime as coordinator};",
                       "fn copy(process: &mut UserProcess) {}",
                       "use crate::paging::AddressSpace;"]:
            with self.subTest(source=source):
                self.assertTrue(dependency.violations(path, source))
        self.assertEqual(dependency.violations(path, "use crate::{syscall, user_copy};"), [])

    def test_renderer_cannot_gain_process_handle_authority(self):
        path = Path("kernel/src/display/manager.rs")
        for source in [
            "use crate::{process_handle::{ProcessHandles}};",
            "use crate::{file_handle::{FileHandles}};",
            "fn draw(files: &mut FileHandles) {}",
            "fn draw(handles: &mut ProcessHandles) {}",
            "fn draw(generations: &mut GenerationSequence) {}",
        ]:
            with self.subTest(source=source):
                self.assertTrue(dependency.violations(path, source))


if __name__ == "__main__":
    unittest.main()
