#!/usr/bin/env python3
"""Retained evidence admission checks; changes occur only in temporary copies."""
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import tempfile

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('f4_qualified_replay', HERE / 'replay.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def rejected(path):
    try:
        module.replay(path)
    except (ValueError, OSError, KeyError):
        return
    raise AssertionError('modified or incomplete proof was admitted')


with tempfile.TemporaryDirectory(prefix='genos-f4-replay-') as temporary:
    proof = Path(temporary) / 'proof'
    shutil.copytree(HERE, proof, ignore=shutil.ignore_patterns('__pycache__'))
    module.replay(proof)
    log = proof / 'full-test.txt'
    original = log.read_bytes()
    log.write_bytes(original + b'changed proof\n')
    rejected(proof)
    log.write_bytes(original)
    record = proof / 'result.json'
    original_record = record.read_bytes()
    result = json.loads(original_record)
    result['source_commit'] = '0' * 40
    record.write_text(json.dumps(result))
    index_file = proof / 'index.json'
    original_index = index_file.read_bytes()
    index = json.loads(original_index)
    index['files_sha256']['result.json'] = hashlib.sha256(record.read_bytes()).hexdigest()
    index_file.write_text(json.dumps(index))
    rejected(proof)
    record.write_bytes(original_record)
    index_file.write_bytes(original_index)
    log.unlink()
    rejected(proof)
    log.write_bytes(original)
    module.replay(proof)
print('F4 replay rejection checks passed: original, changed bytes, falsified source with updated hash, missing artifact, restored proof.')
