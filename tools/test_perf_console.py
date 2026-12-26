"""Metric integrity, bounded serial work and fixture cleanup regressions."""
import io
from pathlib import Path
import socket
import tempfile
import time
import unittest
from unittest.mock import Mock, patch

import perf_console as perf


class ConsolePerformanceTests(unittest.TestCase):
    def test_numeric_records_reject_missing_duplicate_negative_and_unknown(self):
        self.assertEqual(perf.numeric("M a=1 b=2", "M", "a b"), {"a": 1, "b": 2})
        for text in ("M a=1", "M a=1 b=2 a=3", "M a=-1 b=2", "M a=1 b=２",
                     "M a=1 b=2 c=3", "wrong a=1 b=2", "M a=1 b=two"):
            with self.assertRaises(ValueError):
                perf.numeric(text, "M", "a b")

    def test_spread_retains_outlier_and_rejects_insufficient_samples(self):
        self.assertEqual(perf.spread([2, 100, 1]), {"n": 3, "min": 1, "median": 2, "max": 100, "range": 99})
        for values in ([], [1, 2], [0, -1, 2], [True, 1, 2]):
            with self.assertRaises(ValueError):
                perf.spread(values)

    def test_native_resource_conversion_retains_raw_units(self):
        raw = [0, 0, 24_000_000, 12_000_000, 5, 7, 0, 0, 4096, 0, 0, 0]
        sample = perf.decode_rusage(raw, 125, 3)
        self.assertEqual(sample["cpu_seconds"], 1.5)
        self.assertEqual(sample["rss_kib"], 4)
        self.assertEqual(sample["interrupt_wakeups"], 7)
        self.assertEqual(sample["raw_u64"], raw)
        for values, numer, denom in (([], 1, 1), (raw, 0, 1), (raw, 1, 0)):
            with self.assertRaises(ValueError):
                perf.decode_rusage(values, numer, denom)

    def session(self):
        session = object.__new__(perf.Session)
        session.pending = bytearray()
        session.started = time.monotonic_ns()
        session.events = []
        session.total = 0
        session.serial = io.BytesIO()
        session.guest = Mock()
        session.guest.poll.return_value = None
        return session

    def test_serial_exhaustion_exit_and_deadline_fail_closed(self):
        session = self.session()
        session.total = perf.BYTE_LIMIT
        with patch.object(perf.select, "select", return_value=([session.guest.stdout], [], [])), \
                patch.object(perf.os, "read", return_value=b"x"):
            with self.assertRaisesRegex(ValueError, "byte budget"):
                session.receive(time.monotonic() + 1)
        session.guest.poll.return_value = 0
        with self.assertRaisesRegex(RuntimeError, "exited"):
            session.receive(time.monotonic() + 1)
        session.guest.poll.return_value = None
        with self.assertRaises(TimeoutError):
            session.receive(time.monotonic() - 1)

    def test_guest_failure_and_unexpected_prompt_never_measure_success(self):
        for marker in ("KERNEL PANIC", "PERF_FAILED", "PERF_NET_FAILED", "EXCEPTION_FATAL"):
            session = self.session()
            session.pending.extend((marker + "\n").encode())
            with self.assertRaises(ValueError):
                session.line(time.monotonic() + 1)
        session = self.session()
        session.pending.extend(b"genos> stale")
        with self.assertRaises(ValueError):
            session.prompt(time.monotonic() + 1)

    def test_ordered_command_rejects_stale_phase_or_duplicate(self):
        for lines in (["B", "A"], ["A", "A", "B"]):
            session = self.session()
            session.line = Mock(side_effect=lines)
            session.prompt = Mock()
            with self.assertRaises(ValueError):
                session.command("perf", ["A", "B"])
        session = self.session()
        session.line = Mock(side_effect=["M a=1", "M a=1", "B"])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            session.command("perf", ["M *", "B"])
        session = self.session()
        session.line = Mock(side_effect=["A", "B"])
        session.prompt = Mock()
        self.assertEqual(session.command("perf", ["A", "B"])["lines"], ["A", "B"])

    def test_failed_sample_always_reaps_guest_and_writes_partial_record(self):
        with tempfile.TemporaryDirectory(prefix="genos-perf-test-") as temporary:
            directory = Path(temporary)
            (directory / "disk").write_bytes(b"fixture")
            session = Mock()
            session.ready.side_effect = TimeoutError("injected deadline")
            with patch.object(perf, "Session", return_value=session):
                with self.assertRaises(TimeoutError):
                    perf.run_sample(directory, directory, directory / "disk", "PERF_1")
            session.close.assert_called_once()
            self.assertIn("data_image_initial_sha256", (directory / "sample.json").read_text())

    def test_local_echo_payloads_and_cleanup(self):
        with perf.EchoServices(tcp_port=0, udp_port=0) as services:
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
                udp.settimeout(2)
                udp.sendto(perf.DATA.encode(), services.sockets[0].getsockname())
                self.assertEqual(udp.recv(129), perf.DATA.encode())
            with socket.create_connection(services.sockets[1].getsockname(), timeout=2) as tcp:
                tcp.sendall(perf.DATA.encode())
                payload = bytearray()
                while len(payload) < 128:
                    payload.extend(tcp.recv(128 - len(payload)))
                self.assertEqual(payload, perf.DATA.encode())
                self.assertEqual(tcp.recv(1), b"")
        # Both fixtures must relinquish their ports and threads on exit.
        with perf.EchoServices(tcp_port=0, udp_port=0) as services:
            pass




class CandidateBudgetTests(unittest.TestCase):
    def test_linux_process_time_and_resident_pages(self):
        fields = ["S"] + ["0"] * 21
        fields[11], fields[12], fields[21] = "250", "50", "7"
        raw = "123 (QEMU ) worker) " + " ".join(fields)
        result = perf.linux_sample(raw, 100, 4096)
        self.assertEqual(result["cpu_seconds"], 3)
        self.assertEqual(result["rss_kib"], 28)
        for stat in [raw[:-2], raw + "x", raw.replace("250", "-1")]:
            with self.assertRaises(ValueError):
                perf.linux_sample(stat, 100, 4096)

    def test_extremes_not_medians_trigger_limits(self):
        limits = {"profile": "p", "metrics": {"cost": {"ceiling": 4}, "rate": {"floor": 2}},
                  "sampled_masked_callback_ceiling_raw_tsc": 4}
        names = ["cost", "rate", "masked_callback_max_tsc"]
        for values, expected in [([2, 3, 4], []), ([1, 3, 5], names)]:
            summaries = dict.fromkeys(names, perf.spread(values))
            self.assertEqual([v["metric"] for v in perf.evaluate_budgets(limits, "p", summaries)], expected)
        with self.assertRaises(ValueError):
            perf.evaluate_budgets(limits, "p", {})
        for invalid in [float("nan"), float("inf")]:
            with self.assertRaises(ValueError):
                perf.spread([1, 2, invalid])


if __name__ == "__main__":
    unittest.main()
