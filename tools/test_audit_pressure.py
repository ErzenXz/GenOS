"""Replay rejects failed, corrupted and falsely promoted pressure evidence."""
import hashlib
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

from audit_pressure import REQUIRED_FILES, archived_patch, archived_templates, audit
from qualify import patch_fixture, validate_log
from test_cpu_paging import CAPABILITIES_ID, START_ID, STATUS_ID
from test_cpu_paging_harness import valid_qmp
from test_qualify import valid_log


def save(root, manifest):
    (root / 'manifest.json').write_text(json.dumps(manifest))


def rehash(root, manifest):
    manifest['files_sha256'] = {name: hashlib.sha256((root/name).read_bytes()).hexdigest()
                                for name in REQUIRED_FILES}
    manifest['fixture_sha256'] = manifest['files_sha256']['fixture.patch']
    save(root, manifest)


def evidence(root, seconds=1800):
    for name in REQUIRED_FILES:
        (root/name).write_text('retained data\n')
    (root/'serial.log').write_text(valid_log())
    messages = valid_qmp()
    (root/'qmp.json').write_text(json.dumps(messages))
    (root/'qmp-received.jsonl').write_text(''.join(json.dumps(m)+'\n' for m in messages))
    commands = [{'execute': command, 'id': identity} for command, identity in
                [('qmp_capabilities', CAPABILITIES_ID), ('cont', START_ID), ('query-status', STATUS_ID)]]
    (root/'qmp-sent.jsonl').write_text(''.join(json.dumps(m)+'\n' for m in commands))
    transport = {'status': 'passed', 'requested_pressure_seconds': seconds,
                 'actual_pressure_seconds': seconds + .1}
    (root/'run.json').write_text(json.dumps(transport))
    manifest = {'status': 'passed', 'source_clean': True, 'commit': 'a'*40,
                'requested_seconds': seconds, 'qualifies_24h': seconds == 86400,
                'archive_sha256': 'b'*64, 'image_sha256': 'c'*64,
                'initial_data_sha256': 'd'*64, 'final_data_sha256': 'e'*64,
                'transport': transport, 'result': validate_log(valid_log())}
    rehash(root, manifest)
    return manifest


class PressureAuditTests(unittest.TestCase):
    def test_short_smoke_does_not_qualify_and_full_duration_does(self):
        for seconds in (1, 1800, 86400):
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary); evidence(root, seconds)
                self.assertIs(audit(root)['qualifies_24h'], seconds == 86400)

    def test_short_large_file_checkpoint_replay_requires_complete_smoke(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            manifest = evidence(root)
            manifest.update(status='incomplete', file_bytes=1048576)
            rehash(root, manifest)
            with self.assertRaises(ValueError):
                audit(root)
            marker = 'PRESSURE_FILE bytes=1048576 verified=true overflow=denied'
            log = valid_log().replace('slot=0\n', 'slot=0\n' + marker + '\n')
            (root / 'serial.log').write_text(log)
            rehash(root, manifest)
            self.assertEqual(audit(root)['status'], 'incomplete')

    def test_failed_dirty_wrong_scope_and_totals_rejected(self):
        for field, value in [('status', 'failed'), ('source_clean', False), ('commit', 'a'*39),
                             ('archive_sha256', 'x'*64), ('image_sha256', None), ('result', {}),
                             ('initial_data_sha256', ''), ('final_data_sha256', 'x'),
                             ('requested_seconds', 0), ('requested_seconds', True),
                             ('requested_seconds', 86401), ('qualifies_24h', True)]:
            with self.subTest(field=field, value=value), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary); manifest = evidence(root)
                manifest[field] = value; save(root, manifest)
                with self.assertRaises(ValueError): audit(root)

    def test_transport_duration_and_manifest_agreement_rejected(self):
        for field, value in [('status', 'failed'), ('requested_pressure_seconds', 1),
                             ('actual_pressure_seconds', 1799), ('actual_pressure_seconds', float('nan')),
                             ('actual_pressure_seconds', float('inf')), ('actual_pressure_seconds', True)]:
            with self.subTest(field=field, value=value), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary); manifest = evidence(root)
                transport = manifest['transport'].copy(); transport[field] = value
                manifest['transport'] = transport
                (root/'run.json').write_text(json.dumps(transport)); rehash(root, manifest)
                with self.assertRaises(ValueError): audit(root)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary); manifest = evidence(root)
            manifest['transport']['actual_pressure_seconds'] += 1; save(root, manifest)
            with self.assertRaises(ValueError): audit(root)

    def test_missing_and_corrupted_artifacts_rejected(self):
        for name in REQUIRED_FILES:
            for mode in ('omit', 'delete', 'corrupt'):
                with self.subTest(name=name, mode=mode), tempfile.TemporaryDirectory() as temporary:
                    root = Path(temporary); manifest = evidence(root)
                    if mode == 'omit': del manifest['files_sha256'][name]
                    elif mode == 'delete': (root/name).unlink()
                    else: (root/name).write_text('corrupted')
                    save(root, manifest)
                    with self.assertRaises(ValueError): audit(root)

    def test_unsafe_paths_digests_and_symlinks_rejected(self):
        for name, digest in [('../escape', 'a'*64), ('/tmp/escape', 'a'*64),
                             ('manifest.json', 'a'*64), ('serial.log', 'z'*64)]:
            with self.subTest(name=name), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary); manifest = evidence(root)
                manifest['files_sha256'][name] = digest; save(root, manifest)
                with self.assertRaises(ValueError): audit(root)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary); evidence(root)
            (root/'serial.log').unlink(); (root/'serial.log').symlink_to(root/'build.log')
            with self.assertRaises(ValueError): audit(root)

    def test_rehashed_bad_qmp_and_truncated_serial_rejected(self):
        for name, contents in [('qmp-received.jsonl', '{}\n'), ('qmp-sent.jsonl', '{}\n'),
                               ('qmp-sent.jsonl', '{}'), ('serial.log', valid_log().rsplit('PRESSURE_COMPLETE', 1)[0])]:
            with self.subTest(name=name), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary); manifest = evidence(root)
                (root/name).write_text(contents); rehash(root, manifest)
                with self.assertRaises(ValueError): audit(root)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary); manifest = evidence(root)
            messages = valid_qmp(); messages[-1]['return']['running'] = False
            (root/'qmp.json').write_text(json.dumps(messages))
            (root/'qmp-received.jsonl').write_text(''.join(json.dumps(m)+'\n' for m in messages))
            rehash(root, manifest)
            with self.assertRaises(ValueError): audit(root)

    def test_archived_templates_are_literals_never_executed(self):
        good = b"MAIN_FIXTURE = 'main'; STORAGE_FIXTURE = 'storage'"
        self.assertEqual(archived_templates(good)['MAIN_FIXTURE'], 'main')
        for source in (b'', good+b"; MAIN_FIXTURE='duplicate'", b'MAIN_FIXTURE=7; STORAGE_FIXTURE="s"',
                       b'MAIN_FIXTURE=__import__("os").system("false"); STORAGE_FIXTURE="s"'):
            with self.subTest(source=source), self.assertRaises(ValueError): archived_templates(source)

    def test_source_replay_reconstructs_exact_additive_patch(self):
        source = Path(__file__).resolve().parents[1]
        names = ['tools/qualify.py', 'kernel/src/main.rs', 'kernel/src/storage.rs']
        archive = io.BytesIO()
        with tarfile.open(fileobj=archive, mode='w') as tree:
            for name in names:
                data = (source/name).read_bytes()
                info = tarfile.TarInfo(name); info.size = len(data)
                tree.addfile(info, io.BytesIO(data))
        archive = archive.getvalue()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary); manifest = evidence(root)
            fixture = root/'fixture'; fixture.mkdir()
            for name in names[1:]:
                target = fixture/name; target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes((source/name).read_bytes())
            expected = patch_fixture(fixture)
            self.assertEqual(archived_patch(archive), expected)
            (root/'fixture.patch').write_text(expected)
            manifest['archive_sha256'] = hashlib.sha256(archive).hexdigest(); rehash(root, manifest)
            with patch('audit_pressure.subprocess.check_output', return_value=archive):
                self.assertTrue(audit(root, source)['source_archive_replayed'])
            manifest['archive_sha256'] = 'f'*64; save(root, manifest)
            with patch('audit_pressure.subprocess.check_output', return_value=archive), self.assertRaises(ValueError):
                audit(root, source)


if __name__ == '__main__':
    unittest.main()
