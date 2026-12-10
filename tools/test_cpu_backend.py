"""Host-only admission and QMP protocol checks for CPU qualification."""
import json
from pathlib import Path
import unittest
from unittest.mock import MagicMock, call, patch

from cpu_backend import (QMP_BYTE_LIMIT, QMP_MESSAGE_LIMIT, preflight,
                         qmp_command, verify_accelerator)


CPUINFO = "vendor_id : GenuineIntel\nmodel name : test CPU\nflags : sse sse2 smep smap\n\nvendor_id : ignored\n"


class BackendTests(unittest.TestCase):
    def test_tcg_requires_no_hardware_access(self):
        with patch("cpu_backend.os.open", side_effect=AssertionError("unexpected device access")):
            self.assertEqual(preflight("tcg"), {"cpu_backend": "tcg"})
        with self.assertRaises(ValueError):
            preflight("auto")

    def test_kvm_rejects_unsupported_platform_before_access(self):
        for system, machine in (("Darwin", "x86_64"), ("Linux", "aarch64")):
            with self.subTest(system=system, machine=machine), \
                    patch("cpu_backend.platform.system", return_value=system), \
                    patch("cpu_backend.platform.machine", return_value=machine), \
                    patch("cpu_backend.os.open") as opened:
                with self.assertRaisesRegex(RuntimeError, "Linux x86_64"):
                    preflight("kvm")
                opened.assert_not_called()

    def run_preflight(self, ioctl_results, open_error=None):
        with patch("cpu_backend.platform.system", return_value="Linux"), \
                patch("cpu_backend.platform.machine", return_value="x86_64"), \
                patch("cpu_backend.platform.uname") as uname, \
                patch("cpu_backend.Path.read_text", return_value=CPUINFO), \
                patch("cpu_backend.os.open", return_value=21, side_effect=open_error), \
                patch("fcntl.ioctl", side_effect=ioctl_results) as ioctl, \
                patch("cpu_backend.os.close") as close:
            uname.return_value._asdict.return_value = {"release": "test-kernel"}
            try:
                return preflight("kvm"), ioctl, close
            except Exception:
                self.last_ioctl, self.last_close = ioctl, close
                raise

    def test_kvm_requires_api_and_vm_creation_and_retains_identity(self):
        result, ioctl, close = self.run_preflight([12, 22])
        self.assertEqual(result["cpu_backend"], "kvm")
        self.assertEqual(result["kvm_api_version"], 12)
        self.assertEqual(result["host_cpu"]["vendor_id"], "GenuineIntel")
        self.assertEqual(result["host_cpu"]["model name"], "test CPU")
        self.assertIn("release", result["host_uname"])
        self.assertEqual(ioctl.call_args_list, [call(21, 0xAE00, 0), call(21, 0xAE01, 0)])
        self.assertEqual(close.call_args_list, [call(22), call(21)])

    def test_kvm_fails_closed_and_closes_open_descriptors(self):
        for responses, error in (([11], RuntimeError), ([12, OSError("no VM")], OSError),
                                 ([OSError("no API")], OSError), ([12, -1], RuntimeError)):
            with self.subTest(responses=responses), self.assertRaises(error):
                self.run_preflight(responses)
            self.last_close.assert_called_once_with(21)
        with self.assertRaises(PermissionError):
            self.run_preflight([], PermissionError("device denied"))
        self.last_ioctl.assert_not_called()
        self.last_close.assert_not_called()

    def test_kvm_rejects_missing_host_identity(self):
        with patch("cpu_backend.platform.system", return_value="Linux"), \
                patch("cpu_backend.platform.machine", return_value="x86_64"), \
                patch("cpu_backend.platform.uname") as uname, \
                patch("cpu_backend.Path.read_text", return_value="flags : sse\n"), \
                patch("cpu_backend.os.open") as opened:
            uname.return_value._asdict.return_value = {"release": "test-kernel"}
            with self.assertRaisesRegex(RuntimeError, "host CPU identity"):
                preflight("kvm")
            opened.assert_not_called()

    def test_accelerator_readback_requires_exact_booleans(self):
        verify_accelerator("tcg", {"enabled": False, "present": True})
        verify_accelerator("kvm", {"enabled": True, "present": True})
        for backend, result in (("kvm", {"enabled": False, "present": True}),
                                ("kvm", {"enabled": True, "present": False}),
                                ("kvm", {"enabled": 1, "present": True}),
                                ("tcg", {"enabled": 0}), ("tcg", {"enabled": True}),
                                ("tcg", {}), ("kvm", None)):
            with self.subTest(backend=backend, result=result), self.assertRaises(RuntimeError):
                verify_accelerator(backend, result)
        with self.assertRaises(ValueError):
            verify_accelerator("auto", {})


class QmpTests(unittest.TestCase):
    def exchange(self, responses, request=None):
        wire = MagicMock()
        wire.__enter__.return_value = wire
        wire.read1.side_effect = [item if isinstance(item, bytes) else json.dumps(item).encode() + b"\n"
                                  for item in responses] + [b""]
        connection = MagicMock()
        connection.__enter__.return_value = connection
        connection.makefile.return_value = wire
        transcript = []
        with patch("cpu_backend.socket.socket", return_value=connection):
            try:
                result = qmp_command(Path("/tmp/test.qmp"), request or {"execute": "query-kvm"}, transcript)
            finally:
                self.transcript, self.wire, self.connection = transcript, wire, connection
        return result

    def test_greeting_capabilities_events_and_matching_result_are_retained(self):
        result = {"present": True, "enabled": True}
        self.assertEqual(self.exchange([
            {"QMP": {"version": {}}},
            {"event": "STOP"},
            {"return": {}, "id": "genos-cpu-capabilities"},
            {"return": result, "id": 7},
        ], {"execute": "query-kvm", "id": 7}), result)
        self.assertEqual(len(self.transcript), 6)
        self.assertEqual([item["message"]["execute"] for item in self.transcript
                          if item["direction"] == "sent"], ["qmp_capabilities", "query-kvm"])
        self.connection.connect.assert_called_once_with("/tmp/test.qmp")
        self.assertEqual(self.connection.settimeout.call_args_list[0], call(10))
        self.assertTrue(all(0 < item.args[0] <= 10
                            for item in self.connection.settimeout.call_args_list))
        self.assertEqual(self.wire.flush.call_count, 2)

    def test_rejects_missing_greeting_error_wrong_id_and_absent_return(self):
        greeting = {"QMP": {"version": {}}}
        cap = {"return": {}, "id": "genos-cpu-capabilities"}
        cases = [[], [{}], [greeting, {"error": {"class": "Nope"}, "id": cap["id"]}],
                 [greeting, cap, {"error": {"class": "Nope"}, "id": "genos-cpu-request"}],
                 [greeting, cap, {"return": {}, "id": "wrong"}],
                 [greeting, cap, {"id": "genos-cpu-request"}],
                 [greeting, cap, []]]
        for responses in cases:
            with self.subTest(responses=responses), self.assertRaises(RuntimeError):
                self.exchange(responses)

    def test_startup_events_require_a_real_greeting_before_commands(self):
        # The retained failed NX-stack boot received RESUME as its first frame.
        resume = {"timestamp": {"seconds": 1792572021, "microseconds": 838343},
                  "event": "RESUME"}
        result = {"present": False, "enabled": False}
        self.assertEqual(self.exchange([
            resume, {"QMP": {"version": {}}},
            {"return": {}, "id": "genos-cpu-capabilities"},
            {"return": result, "id": "genos-cpu-request"},
        ]), result)
        self.assertEqual(self.transcript[0], {"direction": "received", "message": resume})
        for responses in ([resume], [resume, {}], [resume, {"return": {}}],
                          [resume, {"QMP": None}], [resume] * QMP_MESSAGE_LIMIT):
            with self.subTest(responses=len(responses)), self.assertRaises(RuntimeError):
                self.exchange(responses)
            self.wire.write.assert_not_called()


    def test_invalid_request_is_rejected_before_connecting(self):
        for request in ({}, {"execute": 1}, {"execute": "query-kvm", "id": "genos-cpu-capabilities"}):
            with patch("cpu_backend.socket.socket") as opened, self.assertRaises(ValueError):
                qmp_command(Path("unused"), request, [])
            opened.assert_not_called()

    def test_event_flood_is_bounded_and_closes_the_connection(self):
        with self.assertRaisesRegex(RuntimeError, "message limit"):
            self.exchange([{"QMP": {}}] + [{"event": "STOP"}] * QMP_MESSAGE_LIMIT)
        self.assertEqual(self.wire.read1.call_count, QMP_MESSAGE_LIMIT)
        self.wire.__exit__.assert_called_once()
        self.connection.__exit__.assert_called_once()

    def test_fragmented_and_coalesced_responses_preserve_protocol(self):
        responses = (b'{"QMP":{}}\n'
                     b'{"return":{},"id":"genos-cpu-capabilities"}\n'
                     b'{"event":"STOP"}\n'
                     b'{"return":{"enabled":false},"id":"genos-cpu-request"}\n')
        for chunks in ([responses], [bytes([byte]) for byte in responses]):
            with self.subTest(chunks=len(chunks)):
                self.assertEqual(self.exchange(chunks), {"enabled": False})

    def test_oversized_stream_and_partial_line_fail_closed(self):
        for chunks in ([b"x" * 65536] * (QMP_BYTE_LIMIT // 65536), [b'{"QMP":']):
            with self.subTest(size=sum(map(len, chunks))), \
                    patch("cpu_backend.socket.socket") as opened:
                connection = opened.return_value.__enter__.return_value
                wire = connection.makefile.return_value.__enter__.return_value
                wire.read1.side_effect = chunks + [b""]
                with self.assertRaises(RuntimeError):
                    qmp_command(Path("unused"), {"execute": "query-kvm"}, [])
                connection.makefile.return_value.__exit__.assert_called_once()
                opened.return_value.__exit__.assert_called_once()

    def test_deadline_bounds_trickling_and_buffered_events(self):
        for chunks in ([b'{"Q', b'MP":{}}\n'],
                       [b'{"QMP":{}}\n{"event":"STOP"}\n'],
                       [b'{"event":"RESUME"}\n{"QMP":{}}\n']):
            with self.subTest(chunks=chunks), \
                    patch("cpu_backend.socket.socket") as opened, \
                    patch("cpu_backend.time.monotonic", side_effect=[0, 1, 11]):
                connection = opened.return_value.__enter__.return_value
                wire = connection.makefile.return_value.__enter__.return_value
                wire.read1.side_effect = chunks
                with self.assertRaisesRegex(TimeoutError, "deadline"):
                    qmp_command(Path("unused"), {"execute": "query-kvm"}, [])
                self.assertEqual(wire.read1.call_count, 1)
                connection.makefile.return_value.__exit__.assert_called_once()
                opened.return_value.__exit__.assert_called_once()

    def test_socket_failure_closes_the_exchange(self):
        with patch("cpu_backend.socket.socket") as opened:
            connection = opened.return_value.__enter__.return_value
            wire = connection.makefile.return_value.__enter__.return_value
            wire.read1.side_effect = TimeoutError("stalled QMP")
            with self.assertRaises(TimeoutError):
                qmp_command(Path("unused"), {"execute": "query-kvm"}, [])
            connection.makefile.return_value.__exit__.assert_called_once()
            opened.return_value.__exit__.assert_called_once()


if __name__ == "__main__":
    unittest.main()
