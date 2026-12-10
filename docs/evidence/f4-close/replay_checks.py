#!/usr/bin/env python3
"""Prove the replay refuses changed, missing and falsified retained proof."""
from pathlib import Path
import contextlib
import hashlib
import io
import json
import shutil
import tempfile
from replay import ROOT, replay


def rewrite_index(root, index):
    (root / 'index.json').write_text(json.dumps(index, indent=2) + '\n')


def rehash(root, index, name):
    index['files_sha256'][name] = hashlib.sha256((root / name).read_bytes()).hexdigest()
    rewrite_index(root, index)


def changed(root, index):
    path = root / 'commands/targeted-copy.txt'
    path.write_text(path.read_text() + 'changed\n')


def missing(root, index):
    (root / 'commands/targeted-copy.txt').unlink()


def false_source(root, index):
    path = root / 'commands/targeted-copy.json'
    record = json.loads(path.read_text())
    record['commit'] = '0' * 40
    path.write_text(json.dumps(record, indent=2) + '\n')
    rehash(root, index, 'commands/targeted-copy.json')


def omit_fixture(root, index):
    index['campaigns']['retirement'].pop()
    rewrite_index(root, index)


def omit_owner(root, index):
    from replay import OWNER
    path = root / index['owner_serial']
    path.write_text(path.read_text().replace(OWNER, 'OMITTED_PROCESS_OWNER'))
    rehash(root, index, index['owner_serial'])


def main():
    with contextlib.redirect_stdout(io.StringIO()):
        replay(ROOT)
    print('F4_CLOSE_REPLAY_POSITIVE_OK')
    for mutate, expected in [(changed, 'artifact changed'), (missing, 'missing/linked artifact'),
                             (false_source, 'command did not pass'),
                             (omit_fixture, 'missing pointer retirement fixture'),
                             (omit_owner, 'missing/duplicate direct process-owner proof')]:
        with tempfile.TemporaryDirectory(prefix='genos-f4-close-replay-') as temporary:
            root = Path(temporary) / 'evidence'
            shutil.copytree(ROOT, root)
            index = json.loads((root / 'index.json').read_text())
            mutate(root, index)
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    replay(root)
            except ValueError as error:
                if expected not in str(error):
                    raise
                print('F4_CLOSE_REPLAY_REJECTION_OK ' + expected)
            else:
                raise AssertionError('falsified evidence accepted')


if __name__ == '__main__':
    main()
