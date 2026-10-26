"""Regression inputs for fail-closed device evidence acceptance."""
import unittest

from test_virtio_vm import NORMAL, check_markers


class EvidenceTests(unittest.TestCase):
    def test_exact_ordered_device_matrix(self):
        check_markers("boot\r\n" + "\r\n".join(NORMAL), NORMAL)

    def test_missing_forged_reordered_or_duplicate_marker_fails(self):
        for lines in [NORMAL[:-1], NORMAL + [NORMAL[-1]],
                      [NORMAL[1], NORMAL[0]] + NORMAL[2:],
                      NORMAL[:-1] + ["prefix " + NORMAL[-1]],
                      NORMAL[:-1] + [NORMAL[-1] + " suffix"]]:
            with self.assertRaises(RuntimeError):
                check_markers("\n".join(lines), NORMAL)


if __name__ == "__main__":
    unittest.main()
