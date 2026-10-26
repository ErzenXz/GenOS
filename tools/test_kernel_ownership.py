"""Negative, capacity and cleanup regression tests for ownership admission."""
import copy
from pathlib import Path
import tempfile
import unittest

import check_kernel_ownership as ownership


class OwnershipTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / "kernel/src").mkdir(parents=True)
        self.source = self.root / "kernel/src/state.rs"
        self.source.write_text("static STATE: Cell = Cell::new();\n")
        self.records = [dict(path="kernel/src/state.rs", names=["STATE"],
                             scope="reference", **{"class": "coordinator-owned"},
                             contract="Private scoped callback; Busy refuses before access.")]

    def test_complete_record_and_removal_cleanup(self):
        self.assertEqual(ownership.validate(self.root, self.records), 1)
        self.source.unlink()
        with self.assertRaisesRegex(ValueError, "stale="):
            ownership.validate(self.root, self.records)
        self.assertEqual(ownership.validate(self.root, []), 0)

    def test_new_feature_root_raw_mutation_and_alias_are_not_silently_admitted(self):
        for declaration in ["#[cfg(feature = \"new\")] static ADDED: Cell = new();",
                            "static mut ADDED: u64 = 0;",
                            "static ADDED: &Cell = &STATE;"]:
            self.source.write_text("static STATE: Cell = new();\n" + declaration)
            with self.assertRaisesRegex(ValueError, "missing=.*ADDED"):
                ownership.validate(self.root, self.records)

    def test_comments_literals_lifetimes_externs_and_array_semicolons(self):
        source = '''
        // static COMMENT: Cell = new();
        const TEXT: &str = r#"static STRING: Cell = new();"#;
        type Borrow = &'static mut Cell;
        fn boot(info: &'static genos_abi::BootInfo) {}
        unsafe extern "C" { static LINKER: u8; }
        static ARRAY: [u8; { 32 }] = [0; 32];
        static mut RAW: u64 = 0;
        '''
        self.assertEqual(ownership.declarations(source), {"ARRAY", "RAW"})

    def test_duplicate_empty_invalid_and_incomplete_contracts_refuse(self):
        for field, value in [("names", []), ("names", ["STATE", "STATE"]),
                             ("class", "unreviewed"), ("scope", "unknown"),
                             ("contract", " "), ("path", "../state.rs")]:
            records = copy.deepcopy(self.records)
            records[0][field] = value
            with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                ownership.validate(self.root, records)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            ownership.validate(self.root, self.records * 2)

    def test_large_group_has_exact_coverage_and_recovers_after_refusal(self):
        names = [f"STATE_{index}" for index in range(1024)]
        self.source.write_text("\n".join(f"static {name}: Cell = new();" for name in names))
        records = copy.deepcopy(self.records)
        records[0]["names"] = names
        self.assertEqual(ownership.validate(self.root, records), len(names))
        self.source.write_text(self.source.read_text() + "\nstatic LAST: Cell = new();")
        with self.assertRaisesRegex(ValueError, "missing=.*LAST"):
            ownership.validate(self.root, records)
        records[0]["names"] = names + ["LAST"]
        self.assertEqual(ownership.validate(self.root, records), len(names) + 1)

    def test_symlink_cannot_hide_source_or_import_outside_roots(self):
        for name, target in [("alias.rs", self.source), ("alias", self.source.parent)]:
            alias = self.source.parent / name
            alias.symlink_to(target)
            with self.assertRaisesRegex(ValueError, "symlink"):
                ownership.validate(self.root, self.records)
            alias.unlink()
        self.assertEqual(ownership.validate(self.root, self.records), 1)


if __name__ == "__main__":
    unittest.main()
