#!/usr/bin/env python3
"""Replay retained pressure evidence; a short smoke cannot establish 24 hours."""
from __future__ import annotations

import argparse
import ast
import difflib
import hashlib
import io
import json
import math
from pathlib import Path
import re
import subprocess
import tarfile

from qualify import validate_log
from test_cpu_paging import CAPABILITIES_ID, START_ID, STATUS_ID, validate_qmp
from test_exception_entry import replace_once

REQUIRED_FILES = {'build.log', 'fixture.patch', 'qemu-command.json', 'qemu.log',
                  'serial.log', 'qmp.json', 'qmp-sent.jsonl', 'qmp-received.jsonl', 'run.json'}


def digest(value) -> bool:
    return isinstance(value, str) and re.fullmatch('[0-9a-f]{64}', value) is not None


def archived_templates(source: bytes) -> dict[str, str]:
    result = {}
    for name in ['MAIN_FIXTURE', 'STORAGE_FIXTURE']:
        values = [node.value for node in ast.parse(source).body
                  if isinstance(node, ast.Assign) and any(isinstance(target, ast.Name)
                      and target.id == name for target in node.targets)]
        if len(values) != 1:
            raise ValueError('missing or duplicate archived fixture: ' + name)
        value = ast.literal_eval(values[0])
        if not isinstance(value, str) or not value:
            raise ValueError('malformed archived fixture: ' + name)
        result[name] = value
    return result


def archived_patch(archive: bytes) -> str:
    names = ['kernel/src/main.rs', 'kernel/src/storage.rs']
    with tarfile.open(fileobj=io.BytesIO(archive), mode='r:') as tree:
        def read(name):
            member = tree.getmember(name)
            if not member.isfile():
                raise ValueError('fixture source must be a regular archived file')
            return tree.extractfile(member).read()
        templates = archived_templates(read('tools/qualify.py'))
        before = {name: read(name).decode() for name in names}
    after = before.copy()
    after[names[0]] = replace_once(after[names[0]], 'let (_, persistent_fs) =',
                                 'let (_, mut persistent_fs) =')
    anchor = '        serial::println("PROCESS_GENERATION_STRESS_READY");'
    after[names[0]] = replace_once(after[names[0]], anchor,
        anchor + '\n        run_pressure_qualification(&mut vfs, &mut persistent_fs);') + templates['MAIN_FIXTURE']
    after[names[1]] += templates['STORAGE_FIXTURE']
    return ''.join(''.join(difflib.unified_diff(before[name].splitlines(True), after[name].splitlines(True),
                   fromfile='a/' + name, tofile='b/' + name)) for name in names)


def audit(root: Path, source: Path | None = None) -> dict:
    manifest = json.loads((root / 'manifest.json').read_text())
    seconds = manifest.get('requested_seconds')
    smoke = (type(seconds) is int and seconds < 86400 and manifest.get('status') == 'incomplete'
             and 'failure' not in manifest and manifest.get('file_bytes') == 1048576)
    if ((manifest.get('status') != 'passed' and not smoke) or manifest.get('source_clean') is not True
            or type(seconds) is not int or not 1 <= seconds <= 86400
            or manifest.get('qualifies_24h') is not (seconds == 86400)):
        raise ValueError('failed, dirty, incomplete or wrong-duration pressure evidence')
    commit = manifest.get('commit')
    if not isinstance(commit, str) or re.fullmatch('[0-9a-f]{40}', commit) is None:
        raise ValueError('invalid exact source identity')
    for field in ['archive_sha256', 'fixture_sha256', 'image_sha256',
                  'initial_data_sha256', 'final_data_sha256']:
        if not digest(manifest.get(field)):
            raise ValueError('missing artifact identity: ' + field)
    files = manifest.get('files_sha256')
    if not isinstance(files, dict) or not REQUIRED_FILES <= files.keys():
        raise ValueError('missing raw pressure artifacts')
    for name, expected in files.items():
        if not isinstance(name, str) or not digest(expected):
            raise ValueError('invalid retained artifact digest/path')
        relative = Path(name)
        if (not name or relative.is_absolute() or '..' in relative.parts
                or relative == Path('manifest.json')):
            raise ValueError('unsafe retained artifact path')
        path = root / relative
        if (path.is_symlink() or not path.resolve().is_relative_to(root.resolve())
                or not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != expected):
            raise ValueError('missing, substituted or corrupted artifact: ' + name)
    if files['fixture.patch'] != manifest['fixture_sha256']:
        raise ValueError('fixture identity mismatch')
    transport = json.loads((root / 'run.json').read_text())
    actual = transport.get('actual_pressure_seconds')
    if (manifest.get('transport') != transport or transport.get('status') != 'passed'
            or type(transport.get('requested_pressure_seconds')) is not int
            or transport['requested_pressure_seconds'] != seconds
            or type(actual) not in (int, float) or not math.isfinite(actual) or actual < seconds):
        raise ValueError('failed, inconsistent or prematurely stopped pressure transport')
    result = validate_log((root / 'serial.log').read_text(), large=manifest.get('file_bytes') == 1048576)
    if manifest.get('result') != result:
        raise ValueError('manifest totals disagree with pressure records')
    messages = json.loads((root / 'qmp.json').read_text())
    def records(name):
        raw = (root / name).read_bytes()
        if not raw.endswith(b'\n'):
            raise ValueError('truncated QMP wire transcript')
        return [json.loads(line) for line in raw.splitlines()]
    if records('qmp-received.jsonl') != messages:
        raise ValueError('QMP summary differs from wire replies')
    expected = [{'execute': command, 'id': identity} for command, identity in
                [('qmp_capabilities', CAPABILITIES_ID), ('cont', START_ID), ('query-status', STATUS_ID)]]
    if records('qmp-sent.jsonl') != expected:
        raise ValueError('missing or unexpected QMP commands')
    validate_qmp(messages)
    if source is not None:
        archive = subprocess.check_output(['git', 'archive', '--format=tar', commit], cwd=source, timeout=30)
        if hashlib.sha256(archive).hexdigest() != manifest['archive_sha256']:
            raise ValueError('source archive identity mismatch')
        if hashlib.sha256(archived_patch(archive).encode()).hexdigest() != manifest['fixture_sha256']:
            raise ValueError('fixture differs from preserved production source plus archived probe')
    return {'status': 'passed' if seconds == 86400 else 'incomplete', 'commit': commit, 'requested_seconds': seconds,
            'actual_pressure_seconds': actual, 'qualifies_24h': seconds == 86400, **result,
            'source_archive_replayed': source is not None,
            'scope': 'retained source/trace/hash consistency; not a signed attestation or independent reproduction'}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('evidence', type=Path)
    parser.add_argument('--source', type=Path, default=Path(__file__).resolve().parents[1])
    options = parser.parse_args()
    print(json.dumps(audit(options.evidence, options.source), indent=2))


if __name__ == '__main__':
    main()
