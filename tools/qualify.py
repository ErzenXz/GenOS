#!/usr/bin/env python3
"""F6.6 and console qualification, replay and release comparison."""
from __future__ import annotations
import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
import time

from pressure_vm import boot
from reference_vm import environment
from test_exception_entry import firmware_path, replace_once, require_clean_source

MAIN_FIXTURE = r'''
fn run_pressure_qualification(vfs: &mut RamVfs, fs: &mut storage::PersistentFs) -> ! {
    const PATH: &str = "/USER/PRESSURE.TXT";
    assert!(vfs.find(PATH).is_none());
    // Warm both snapshot slots and the fixed cache before freezing resources.
    assert!(fs.pressure_checkpoint(vfs, PATH, None));
    assert!(fs.pressure_checkpoint(vfs, PATH, None));
    let (baseline, consistent) = memory::snapshot();
    assert!(consistent);
    assert_eq!(userspace::active_process_count(), 0);
    let nodes = vfs.count();
    let mut round = 0u64;
    serial::print("PRESSURE_BASELINE live="); serial::print_u64(baseline.live);
    serial::print(" free="); serial::print_u64(baseline.free);
    serial::print(" nodes="); serial::print_u64(nodes as u64);
    serial::println(" cache=8 dirty=0 active=0");
    serial::println("PRESSURE_READY");
    loop {
        round += 1;
        let started = interrupts::hardware_ticks();
        serial::print("PRESSURE_BEGIN round="); serial::print_u64(round); serial::println("");
        assert!(paging::run_pressure_probe());
        serial::println("PRESSURE_MEMORY quota=64 rejected=2 reclaimed=true");
        // Real Ring 3 stream syscalls: full pool, blocked read/write, peer
        // exit/fault/kill, timeout, cancel, stale authority and exact cleanup.
        userspace::run_stream_probe();
        const SIZE: usize = kernel::vfs::LARGE_FILE_BYTES;
        assert_eq!(vfs.file_limit(), SIZE);
        let bytes = [round as u8; 512];
        assert!(vfs.write(PATH, &bytes).is_ok());
        for offset in (bytes.len()..SIZE).step_by(bytes.len()) {
            assert_eq!(vfs.write_at(PATH, offset, &bytes), Ok(bytes.len()));
        }
        assert_eq!(vfs.write_at(PATH, SIZE, b"x"), Err(kernel::vfs::VfsError::NoSpace));
        assert!(fs.pressure_checkpoint(vfs, PATH, Some(round as u8)));
        assert_eq!(vfs.read(PATH).unwrap().len(), SIZE);
        serial::println("PRESSURE_FILE bytes=1048576 verified=true overflow=denied");
        assert!(vfs.remove(PATH).is_ok());
        assert!(fs.pressure_checkpoint(vfs, PATH, None));
        assert_eq!(vfs.count(), nodes);
        let (after, consistent) = memory::snapshot();
        assert!(consistent && arch::interrupts_enabled());
        assert_eq!(after.live, baseline.live);
        assert_eq!(after.free, baseline.free);
        assert_eq!(after.total, baseline.total);
        assert_eq!(after.regions, baseline.regions);
        assert_eq!(after.allocations - baseline.allocations, after.releases - baseline.releases);
        assert_eq!(after.invalid_releases, baseline.invalid_releases);
        assert_eq!(after.preparation_failures, baseline.preparation_failures);
        assert_eq!(after.allocation_failures, baseline.allocation_failures);
        assert_eq!(userspace::active_process_count(), 0);
        serial::print("PRESSURE_ROUND round="); serial::print_u64(round);
        serial::print(" live="); serial::print_u64(after.live);
        serial::print(" free="); serial::print_u64(after.free);
        serial::print(" nodes="); serial::print_u64(vfs.count() as u64);
        serial::print(" allocations="); serial::print_u64(after.allocations - baseline.allocations);
        serial::print(" releases="); serial::print_u64(after.releases - baseline.releases);
        serial::println(" active=0 cache=8 dirty=0 consistent=yes if=restored");
        // At most one complete batch per 1000 hardware ticks (~10s). The
        // host deadline is monotonic wall time, independent of virtual ticks.
        loop {
            if serial::read_byte() == Some(b'Q') {
                serial::print("PRESSURE_COMPLETE rounds="); serial::print_u64(round);
                serial::println(" active=0 cache=8 dirty=0");
                arch::disable_interrupts();
                arch::halt_loop();
            }
            if interrupts::hardware_ticks() - started >= 1000 { break; }
            core::hint::spin_loop();
        }
    }
}
'''

STORAGE_FIXTURE = r'''
impl PersistentFs {
    // Fixture-only media verification: discard clean cache bytes and read the
    // selected committed snapshot through real ATA PIO, then decode it anew.
    pub fn pressure_checkpoint(&mut self, vfs: &mut RamVfs, path: &str, expected: Option<u8>) -> bool {
        if self.sync(vfs, |_| {}) != CommitOutcome::Committed { return false; }
        if self.cache.entries.iter().any(|entry| entry.dirty) { return false; }
        self.cache.entries.fill(CacheEntry::empty());
        let Some(slot) = self.active_slot else { return false; };
        let verified = with_storage(|state| {
            if self.scan_slot(slot, &mut state.buffer, &mut state.io) != Ok(self.generation) { return false; }
            state.recovery_candidate.clear();
            state.recovery_candidate.init_root();
            if state.recovery_candidate.mkdir("/USER").is_err() { return false; }
            if self.import_slot(slot, &mut state.recovery_candidate, &state.buffer).is_err() { return false; }
            match expected {
                Some(value) => state.recovery_candidate.read(path).is_ok_and(|bytes|
                    bytes.len() == kernel::vfs::LARGE_FILE_BYTES && bytes.iter().all(|b| *b == value)),
                None => state.recovery_candidate.find(path).is_none(),
            }
        });
        verified && self.cache.entries.iter().all(|entry| entry.valid && !entry.dirty)
    }
}
'''


def patch_fixture(root: Path) -> str:
    names = ['kernel/src/main.rs', 'kernel/src/storage.rs']
    before = {name: (root / name).read_text() for name in names}
    if any('pressure_qualification' in value or 'pressure_checkpoint' in value for value in before.values()):
        raise ValueError('pressure fixture already installed')
    after = before.copy()
    after[names[0]] = replace_once(after[names[0]], 'let (_, persistent_fs) =', 'let (_, mut persistent_fs) =')
    anchor = '        serial::println("PROCESS_GENERATION_STRESS_READY");'
    after[names[0]] = replace_once(after[names[0]], anchor,
        anchor + '\n        run_pressure_qualification(&mut vfs, &mut persistent_fs);') + MAIN_FIXTURE
    after[names[1]] += STORAGE_FIXTURE
    for name in names:
        (root / name).write_text(after[name])
    return ''.join(''.join(difflib.unified_diff(before[name].splitlines(True), after[name].splitlines(True),
        fromfile='a/' + name, tofile='b/' + name)) for name in names)


def validate_log(log: str, *, large=False) -> dict:
    lines = log.replace('\r', '').splitlines()
    if any(token in log for token in ['KERNEL PANIC', 'BOOTLOADER_PANIC', '_FAILED', 'GENOS_READY', 'EXCEPTION_FATAL', 'EXCEPTION_TERMINAL']):
        raise ValueError('pressure failure or escaped fixture')
    for proof in ['BOOT_MODE validation', 'MEMORY_PRESSURE_READY owner_limit=64 isolated=true reclaimed=true',
                  'PROCESS_GENERATION_STRESS_READY', 'PRESSURE_READY']:
        if lines.count(proof) != 1:
            raise ValueError('missing or duplicate setup proof: ' + proof)
    setup = [lines.index(proof) for proof in ['BOOT_MODE validation',
        'MEMORY_PRESSURE_READY owner_limit=64 isolated=true reclaimed=true',
        'PROCESS_GENERATION_STRESS_READY', 'PRESSURE_READY']]
    if setup != sorted(setup): raise ValueError('unordered setup')
    start = lines.index('PRESSURE_READY')
    baseline = re.fullmatch(r'PRESSURE_BASELINE live=(\d+) free=(\d+) nodes=(\d+) cache=8 dirty=0 active=0', lines[start-1])
    if baseline is None: raise ValueError('missing exact baseline')
    live, free, nodes = map(int, baseline.groups())
    if not live or not free or not nodes: raise ValueError('invalid baseline')
    pressure = [line for line in lines if 'PRESSURE_' in line and not line.startswith('MEMORY_PRESSURE_READY')]
    if pressure[:2] != [lines[start-1], 'PRESSURE_READY']:
        raise ValueError('unordered pressure window')
    tail = lines[start+1:]
    rounds = allocations = 0
    generation = None
    slot = None
    cursor = 0
    while cursor < len(tail) and tail[cursor].startswith('PRESSURE_BEGIN '):
        rounds += 1
        if tail[cursor] != f'PRESSURE_BEGIN round={rounds}': raise ValueError('unordered round')
        cursor += 1
        if cursor >= len(tail) or tail[cursor] != 'PRESSURE_MEMORY quota=64 rejected=2 reclaimed=true':
            raise ValueError('missing memory quota/cleanup')
        cursor += 1
        begin = cursor
        while cursor < len(tail) and not tail[cursor].startswith('PRESSURE_'): cursor += 1
        records = tail[begin:cursor]
        proof = 'USER_STREAMS_READY partial=true copy_atomic=true waits=true canceled=true peers=true exhausted=true reclaimed=true'
        if records.count(proof) != 1: raise ValueError('missing actual stream fixture proof')
        commits = [line for line in records if line.startswith('PERSISTENT_COMMIT_OK ')]
        if len(commits) != (1 if large else 2): raise ValueError('missing create/delete committed I/O')
        if records.index(proof) > records.index(commits[0]):
            raise ValueError('I/O before stream cleanup')
        if large:
            marker = 'PRESSURE_FILE bytes=1048576 verified=true overflow=denied'
            if tail[cursor:cursor+1] != [marker]:
                raise ValueError('missing large file readback')
            cursor += 1
            if cursor >= len(tail) or not tail[cursor].startswith('PERSISTENT_COMMIT_OK '):
                raise ValueError('missing delete commit')
            commits.append(tail[cursor])
            cursor += 1
        if len(commits) != 2: raise ValueError('missing create/delete committed I/O')
        for commit in commits:
            match = re.fullmatch(r'PERSISTENT_COMMIT_OK generation=(\d+) slot=([01])', commit)
            if match is None: raise ValueError('malformed commit')
            actual_generation, actual_slot = map(int, match.groups())
            if actual_generation < 3 or (generation is not None and
                (actual_generation != generation + 1 or actual_slot == slot)):
                raise ValueError('replayed or unordered commit')
            generation, slot = actual_generation, actual_slot
        result = re.fullmatch(r'PRESSURE_ROUND round=(\d+) live=(\d+) free=(\d+) nodes=(\d+) allocations=(\d+) releases=(\d+) active=0 cache=8 dirty=0 consistent=yes if=restored', tail[cursor]) if cursor < len(tail) else None
        if result is None: raise ValueError('missing exact round result')
        ordinal, actual_live, actual_free, actual_nodes, allocated, released = map(int, result.groups())
        if (ordinal, actual_live, actual_free, actual_nodes) != (rounds, live, free, nodes) or allocated != released or allocated <= allocations:
            raise ValueError('resource leak, missing work or incorrect round')
        allocations = allocated
        cursor += 1
    if rounds == 0 or tail[cursor:] != [f'PRESSURE_COMPLETE rounds={rounds} active=0 cache=8 dirty=0']:
        raise ValueError('missing completion or unexpected continuation')
    if len(pressure) != (4 if large else 3) * rounds + 3: raise ValueError('extra or malformed pressure marker')
    return {'rounds': rounds, 'live_frames_baseline': live, 'free_frames_baseline': free,
            'vfs_nodes_baseline': nodes, 'allocations': allocations, 'releases': allocations,
            'cache_entries': 8, 'dirty_cache_entries': 0, 'active_processes': 0}


def run_pressure(seconds: int, output=None) -> Path:
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(['git', 'archive', '--format=tar', commit], cwd=source, timeout=30)
    evidence = output or source / 'build/pressure-evidence' / str(time.time_ns())
    evidence.mkdir(parents=True)
    manifest = {'status': 'incomplete', 'commit': commit, 'source_clean': True,
                'archive_sha256': hashlib.sha256(archive).hexdigest(), 'requested_seconds': seconds,
                'file_bytes': 1048576, 'qualifies_24h': False, 'scope': 'paced kernel-fixture memory quota, Ring 3 streams and ATA snapshot pressure; excludes C5, network, physical hardware, independent reproduction'}
    try:
        manifest.update(environment(Path(firmware_path()), source))
        with tempfile.TemporaryDirectory(prefix='genos-pressure-') as temporary:
            root = Path(temporary) / 'source'; root.mkdir()
            with tarfile.open(fileobj=io.BytesIO(archive), mode='r:') as tree:
                tree.extractall(root, filter='data')
            patch = patch_fixture(root)
            (evidence / 'fixture.patch').write_text(patch)
            manifest['fixture_sha256'] = hashlib.sha256(patch.encode()).hexdigest()
            with (evidence / 'build.log').open('w') as output:
                subprocess.run(['cargo', 'xtask', 'build-memory-test'], cwd=root, stdout=output,
                               stderr=subprocess.STDOUT, check=True, timeout=600)
            manifest['image_sha256'] = hashlib.sha256((root / 'build/genos.img').read_bytes()).hexdigest()
            manifest['initial_data_sha256'] = hashlib.sha256((root / 'build/genos-data.img').read_bytes()).hexdigest()
            manifest['transport'] = boot(root, evidence, seconds, lambda log: validate_log(log, large=True))
            manifest['result'] = validate_log((evidence / 'serial.log').read_text(), large=True)
            manifest['final_data_sha256'] = hashlib.sha256((root / 'build/genos-data.img').read_bytes()).hexdigest()
            if manifest['transport']['actual_pressure_seconds'] < seconds:
                raise ValueError('premature pressure completion')
            manifest.update(status='passed' if seconds == 86400 else 'incomplete', qualifies_24h=seconds == 86400)
    except BaseException as error:
        manifest.update(status='incomplete' if isinstance(error, KeyboardInterrupt) else 'failed',
                        failure=f'{type(error).__name__}: {error}')
        raise
    finally:
        manifest['files_sha256'] = {str(p.relative_to(evidence)): hashlib.sha256(p.read_bytes()).hexdigest()
                                  for p in sorted(evidence.rglob('*')) if p.is_file()}
        (evidence / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    return evidence


def main() -> None:
    from qualification_run import limit_files
    limit_files()
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='mode', required=True)
    lifecycle = commands.add_parser('lifecycle', help='10000 cycles with 1800s VM and 600s build deadlines')
    lifecycle.add_argument('--faults', action='store_true')
    pressure = commands.add_parser('pressure', help='timed single boot pressure (default 24h)')
    pressure.add_argument('--output', type=Path)
    pressure.add_argument('--seconds', type=int, default=86400)
    from qualification_run import PLANS, run, compare_builds
    repro = commands.add_parser('reproduce', help='compare two clean release builds')
    repro.add_argument('output', type=Path)
    repro.add_argument('--image', action='store_true', help='include userspace, initrd and raw FAT image')
    for mode in PLANS:
        lane = commands.add_parser(mode)
        lane.add_argument('output', type=Path)
        lane.add_argument('--audit', action='store_true')
    options = parser.parse_args()
    if options.mode == 'reproduce':
        compare_builds(options.output, options.image)
        return
    if options.mode in PLANS:
        return run(options.mode, options.output, options.audit)
    if options.mode == 'lifecycle':
        subprocess.run([sys.executable, str(Path(__file__).with_name('test_lifecycle_churn.py'))] + (['--faults'] if options.faults else []), check=True)
    else:
        if not 1 <= options.seconds <= 86400: parser.error('seconds must be from 1 through 86400')
        evidence = run_pressure(options.seconds, options.output)
        if options.seconds < 86400:
            sys.exit(f'PRESSURE_INCOMPLETE evidence={evidence}')
        print('PRESSURE_OK evidence=' + str(evidence), flush=True)


if __name__ == '__main__':
    main()
