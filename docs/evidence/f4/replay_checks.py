#!/usr/bin/env python3
"""Reject corrupted, missing and falsified retained proof capsules."""
import contextlib
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import shutil
import tempfile

ROOT = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('f4_replay', ROOT / 'replay.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def denied(root, expected):
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            module.replay(root)
    except ValueError as error:
        if expected not in str(error):
            raise
        print('REPLAY_REJECTION_OK ' + expected)
    else:
        raise ValueError('corrupted evidence was accepted')


with tempfile.TemporaryDirectory(prefix='genos-f4-replay-checks-') as temporary:
    root = Path(temporary) / 'evidence'
    shutil.copytree(ROOT, root)
    with contextlib.redirect_stdout(io.StringIO()):
        module.replay(root)
    print('REPLAY_POSITIVE_OK')
    artifact = root / 'targeted/00.txt'
    original = artifact.read_bytes()
    artifact.write_bytes(original + b'forged result\n')
    denied(root, 'artifact changed')
    artifact.write_bytes(original)
    artifact.unlink()
    denied(root, 'missing/linked artifact')
    artifact.write_bytes(original)

    index_path = root / 'index.json'
    index_original = index_path.read_bytes()
    index = json.loads(index_original)
    full_path = root / index['full_suite_result']
    full_original = full_path.read_bytes()
    full = json.loads(full_original)
    full['commit'] = '0' * 40
    full_path.write_text(json.dumps(full))
    index['files_sha256'][index['full_suite_result']] = hashlib.sha256(full_path.read_bytes()).hexdigest()
    index_path.write_text(json.dumps(index))
    denied(root, 'full suite did not pass on clean named source')
    full_path.write_bytes(full_original)
    index_path.write_bytes(index_original)

    case = next((root / 'system/arch-table-access-evidence').glob('*/gdt-repeat'))
    prefix = case.relative_to(root).as_posix() + '/'
    shutil.rmtree(case)
    index = json.loads(index_original)
    index['files_sha256'] = {name: digest for name, digest in index['files_sha256'].items()
                            if not name.startswith(prefix)}
    index_path.write_text(json.dumps(index))
    denied(root, 'missing table fixture')
