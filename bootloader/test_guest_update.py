import unittest
from guest_update import reached


class SelectionLogTests(unittest.TestCase):
    def test_selection_and_readiness_are_separate(self):
        self.assertTrue(reached(b"GENOS_READY\r\n", ""))
        for choice in ("TRIAL", "CONFIRMED", "STABLE", "FALLBACK"):
            marker = f"GENOS_AB_{choice}\r\n".encode()
            self.assertTrue(reached(marker, choice, stop=True))
            self.assertFalse(reached(marker, choice))
            self.assertTrue(reached(marker + b"GENOS_READY\n", choice))

    def test_rejects_missing_wrong_duplicate_or_out_of_order(self):
        for log in (b"GENOS_READY", b"GENOS_AB_STABLE", b"GENOS_AB_TRIAL\nGENOS_AB_TRIAL",
                    b"GENOS_READY\nGENOS_AB_TRIAL", b"prefix GENOS_AB_TRIAL\nGENOS_READY"):
            with self.assertRaises(RuntimeError):
                reached(log, "TRIAL")


if __name__ == "__main__":
    unittest.main()
