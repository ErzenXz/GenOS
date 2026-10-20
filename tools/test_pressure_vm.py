"""Host transport deadlines, resource budgets, ordering and cleanup regressions."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

import pressure_vm
from pressure_vm import SerialWindow, stop_process


class PressureTransportTests(unittest.TestCase):
    def test_timed_stop_is_ready_relative_and_final_is_required(self):
        window = SerialWindow(1800, 0)
        window.feed(b'boot\r\nPRESSURE_READY\r\n', 20)
        self.assertFalse(window.stop_due(1819.99))
        self.assertTrue(window.stop_due(1820))
        window.stopped = 1820
        self.assertFalse(window.stop_due(1821))
        window.feed(b'PRESSURE_COMPLETE rounds=1800\n', 1821)
        self.assertEqual(window.complete, 1821)
        window.check_deadline(2000)

    def test_invalid_options_rejected(self):
        for seconds in (0, -1, 86401, True, 1.5, '30'):
            with self.subTest(seconds=seconds), self.assertRaises(ValueError):
                SerialWindow(seconds, 0)
        SerialWindow(86400, 0)

    def test_startup_inactivity_and_cleanup_deadlines(self):
        window = SerialWindow(1, 0)
        # Continuous boot chatter does not extend the startup budget.
        window.feed(b'boot\n', 119)
        with self.assertRaises(TimeoutError): window.check_deadline(120)
        window = SerialWindow(100, 0)
        window.feed(b'PRESSURE_READY\n', 10)
        window.check_deadline(69.99)
        with self.assertRaises(TimeoutError): window.check_deadline(70)
        window.stopped = 70
        window.feed(b'cleanup\n', 129)
        with self.assertRaises(TimeoutError): window.check_deadline(130)

    def test_partial_records_do_not_extend_liveness(self):
        window = SerialWindow(100, 0)
        window.feed(b'PRESSURE_READY\n', 1)
        window.feed(b'PRESSURE_ROUND', 60)
        with self.assertRaises(TimeoutError): window.check_deadline(61)
        window.feed(b' round=1\n', 62)
        self.assertEqual(window.last_record, 62)

    def test_record_ordering_faults_and_continuation_fail(self):
        for data in (b'PRESSURE_COMPLETE rounds=1\n', b'PRESSURE_READY\nPRESSURE_READY\n',
                     b'KERNEL PANIC\n', b'BOOTLOADER_PANIC\n', b'OTHER_FAILED\n',
                     b'GENOS_READY\n', b'\xff\n'):
            with self.subTest(data=data), self.assertRaises((ValueError, UnicodeDecodeError)):
                SerialWindow(1, 0).feed(data, 1)
        window = SerialWindow(1, 0)
        window.feed(b'PRESSURE_READY\n', 1)
        window.stopped = 2
        with self.assertRaises(ValueError):
            window.feed(b'PRESSURE_COMPLETE rounds=1\nmore\n', 3)

    def test_line_and_total_budgets_reject_exhaustion(self):
        for data in (b'x' * 4097, b'x' * 4097 + b'\n', b'x' * 4097 + b'\r\n'):
            with self.subTest(length=len(data)), self.assertRaises(ValueError):
                SerialWindow(1, 0).feed(data, 1)
        window = SerialWindow(1, 0)
        with patch.object(pressure_vm, 'MAX_SERIAL_BYTES', 5):
            window.feed(b'1234\n', 1)
            with self.assertRaises(ValueError): window.feed(b'\n', 2)

    def test_transport_failure_records_failure_and_reaps_vm(self):
        process = Mock()
        process.poll.return_value = None
        qmp = Mock()
        serial = Mock()
        serial.recv.return_value = b''
        qmp_context = Mock()
        qmp_context.__enter__ = Mock(return_value=qmp)
        qmp_context.__exit__ = Mock(return_value=False)
        serial_context = Mock()
        serial_context.__enter__ = Mock(return_value=serial)
        serial_context.__exit__ = Mock(return_value=False)
        monitor = Mock()
        monitor.messages = []
        with tempfile.TemporaryDirectory() as temporary, \
             patch.object(pressure_vm, 'qemu_args', return_value=['qemu']), \
             patch.object(pressure_vm, 'firmware_path', return_value='/firmware'), \
             patch.object(pressure_vm, 'load_profile', return_value={
                 'boot_drive': 'raw', 'storage_controller': 'controller', 'storage_device': 'device'}), \
             patch.object(pressure_vm.subprocess, 'Popen', return_value=process), \
             patch.object(pressure_vm, 'connect_qmp', side_effect=[qmp_context, serial_context]), \
             patch.object(pressure_vm, 'QmpMonitor', return_value=monitor):
            evidence = Path(temporary)
            with self.assertRaisesRegex(RuntimeError, 'serial disconnected'):
                pressure_vm.boot(evidence, evidence, 1, Mock())
            manifest = json.loads((evidence / 'run.json').read_text())
            self.assertEqual(manifest['status'], 'failed')
            self.assertIsNone(manifest['actual_pressure_seconds'])
            self.assertIn('serial disconnected', manifest['failure'])
        process.terminate.assert_called_once_with()
        process.wait.assert_called_once_with(timeout=5)

    def test_cleanup_terminates_then_waits_or_escalates(self):
        process = Mock()
        process.poll.return_value = None
        stop_process(process)
        process.terminate.assert_called_once_with()
        process.wait.assert_called_once_with(timeout=5)
        process.kill.assert_not_called()
        process = Mock()
        process.poll.return_value = None
        process.wait.side_effect = [subprocess.TimeoutExpired('qemu', 5), 0]
        stop_process(process)
        process.terminate.assert_called_once_with()
        process.kill.assert_called_once_with()
        self.assertEqual(process.wait.call_count, 2)
        process = Mock()
        process.poll.return_value = 1
        stop_process(process)
        process.terminate.assert_not_called()
        process.kill.assert_not_called()


if __name__ == '__main__':
    unittest.main()
