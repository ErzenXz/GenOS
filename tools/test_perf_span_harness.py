"""Measured-release BSP transition campaign acceptance and refusal."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

import perf_console as perf


def snapshot(n):
    return {kind: {"n": n, "inner": n * 3, "upper": n * 5} for kind in perf.SPAN_KINDS}


def workload():
    result = snapshot(2)
    result["SYS"]["n"] = 145
    result["DROP"]["n"] = 3
    return result


def idle(n):
    return {"PERF_CLOCK": {"timer_irqs": n}, "PERF_IDLE": {"polls": 5 * n, "wakes": n},
            "PERF_TIME": {"poll": 8 * n, "total": 10 * n}}


class SpanTests(unittest.TestCase):
    def test_idle_deltas_reject_stalled_inconsistent_or_exhausted_samples(self):
        self.assertEqual(perf.idle_activity(idle(2), idle(4)), {
            "idle_timer_irqs": 2, "idle_guest_polls": 10, "idle_guest_dispatch_wakes": 2, "idle_guest_poll_tsc": 16,
            "idle_guest_loop_tsc": 20, "idle_guest_poll_percent": 80})
        for row, key, value in (("PERF_CLOCK", "timer_irqs", 1), ("PERF_TIME", "total", 10), ("PERF_TIME", "poll", 21),
                                ("PERF_IDLE", "polls", perf.U64_MAX), ("PERF_IDLE", "wakes", 10)):
            after = idle(2)
            after[row][key] = value
            with self.assertRaises(ValueError):
                perf.idle_activity(idle(1), after)

    def test_enforce_inclusive_cumulative_limit_for_every_kind(self):
        result = perf.check_spans(snapshot(1), workload(), 10)
        self.assertEqual(result["span_drop_count"], 2)
        self.assertEqual(result["span_gate_upper_max_tsc"], 10)
        for kind in perf.SPAN_KINDS:
            after = workload()
            after[kind]["upper"] += 1
            with self.assertRaisesRegex(ValueError, kind + " upper"):
                perf.check_spans(snapshot(1), after, 10)
            perf.check_spans(snapshot(1), after, None)

    def test_progress_must_cover_the_actual_workload(self):
        for kind in ("SYS", "DROP"):
            after = workload()
            after[kind]["n"] -= 1
            with self.assertRaisesRegex(ValueError, "checked workload"):
                perf.check_spans(snapshot(1), after, None)

    def test_missing_reordered_duplicate_and_malformed(self):
        session = Mock()
        rows = [f"SPAN_{k} n=1 inner=3 upper=5" for k in perf.SPAN_KINDS]
        session.command.return_value = {"lines": rows}
        self.assertEqual(perf.read_spans(session), snapshot(1))
        for lines in (rows[1:], rows[::-1], rows + rows[:1], rows[:-1] + rows[:1],
                      [rows[0] + " n=2"] + rows[1:]):
            session.command.return_value = {"lines": lines}
            with self.assertRaises(ValueError):
                perf.read_spans(session)

    def test_refuse_regression_exhaustion_impossible_and_stalled_counts(self):
        for key, value in (("n", 1), ("upper", 4), ("inner", 2), ("inner", 11),
                           ("n", perf.U64_MAX), ("upper", perf.U64_MAX), ("n", 150)):
            after = workload()
            after["IRET"][key] = value
            with self.assertRaises(ValueError):
                perf.check_spans(snapshot(1), after, None)

    def test_over_budget_retains_both_samples_and_reaps_guest(self):
        session = Mock()
        session.command.return_value = {"wall_ms": 10}
        session.metrics.side_effect = [idle(1), idle(2)]
        cpu = dict(cpu_seconds=1, rss_kib=1, package_idle_wakeups=1, interrupt_wakeups=1)
        with tempfile.TemporaryDirectory() as temp, patch.object(perf, "Session", return_value=session), \
                patch.object(perf, "cpu_sample", return_value=cpu), patch.object(perf.time, "sleep"), \
                patch.object(perf, "read_spans", side_effect=[snapshot(1), workload()]):
            root = Path(temp)
            disk = root / "disk"
            disk.write_bytes(b"fixture")
            session.started = 0
            session.input_echo.return_value = 1
            session.memory.return_value = {"live": 4}
            with self.assertRaisesRegex(ValueError, "exceeds budget"):
                perf.run_sample(root, root, disk, "nonce", 1)
            result = json.loads((root / "sample.json").read_text())
            self.assertEqual(result["spans_before"], snapshot(1))
            self.assertEqual(result["spans_after"], workload())
            session.close.assert_called_once()


if __name__ == "__main__":
    unittest.main()
