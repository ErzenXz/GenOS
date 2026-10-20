"""Bounded, timed single-boot VM transport for the optional pressure qualification."""
from __future__ import annotations

import json
from pathlib import Path
import socket
import subprocess
import tempfile
import time

from reference_vm import load_profile, qemu_args
from test_cpu_paging import STATUS_ID, validate_qmp
from test_exception_entry import firmware_path
from test_kernel_elf import QmpMonitor, connect_qmp

STARTUP_SECONDS = 120
INACTIVITY_SECONDS = 60
FINAL_SECONDS = 60
MAX_SERIAL_BYTES = 128 * 1024 * 1024
MAX_LINE_BYTES = 4096


class SerialWindow:
    """Account bytes and complete records without retaining the serial history."""
    def __init__(self, seconds: int, now: float):
        if type(seconds) is not int or not 1 <= seconds <= 86400:
            raise ValueError('pressure duration must be an integer from 1 through 86400')
        self.seconds = seconds
        self.started = now
        self.last_record = now
        self.ready = None
        self.stopped = None
        self.complete = None
        self.total = 0
        self.pending = bytearray()

    def feed(self, data: bytes, now: float) -> None:
        self.total += len(data)
        if self.total > MAX_SERIAL_BYTES:
            raise ValueError('serial byte budget exhausted')
        self.pending.extend(data)
        while b'\n' in self.pending:
            record, _, rest = self.pending.partition(b'\n')
            self.pending = bytearray(rest)
            if len(record) > MAX_LINE_BYTES:
                raise ValueError('serial line budget exhausted')
            line = record.rstrip(b'\r').decode('ascii', errors='strict')
            self.last_record = now
            if self.complete is not None:
                raise ValueError('serial continued after pressure completion')
            if any(token in line for token in ('KERNEL PANIC', 'BOOTLOADER_PANIC', '_FAILED',
                                               'GENOS_READY')):
                raise ValueError('guest faulted or escaped pressure harness')
            if line == 'PRESSURE_READY':
                if self.ready is not None or self.stopped is not None:
                    raise ValueError('duplicate or reordered pressure ready')
                self.ready = now
            elif line.startswith('PRESSURE_COMPLETE '):
                if self.ready is None or self.stopped is None:
                    raise ValueError('pressure completed before timed stop request')
                self.complete = now
        if len(self.pending) > MAX_LINE_BYTES:
            raise ValueError('serial line budget exhausted')

    def stop_due(self, now: float) -> bool:
        return self.ready is not None and self.stopped is None and now >= self.ready + self.seconds

    def check_deadline(self, now: float) -> None:
        if self.ready is None and now >= self.started + STARTUP_SECONDS:
            raise TimeoutError('pressure startup deadline expired')
        if self.stopped is not None and self.complete is None and now >= self.stopped + FINAL_SECONDS:
            raise TimeoutError('pressure final cleanup deadline expired')
        if self.complete is None and now >= self.last_record + INACTIVITY_SECONDS:
            raise TimeoutError('pressure record inactivity deadline expired')


def stop_process(process) -> None:
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def boot(root: Path, evidence: Path, seconds: int, validate_serial) -> dict:
    window = SerialWindow(seconds, time.monotonic())
    result = {'status': 'incomplete', 'requested_pressure_seconds': seconds,
              'startup_budget_seconds': STARTUP_SECONDS, 'inactivity_budget_seconds': INACTIVITY_SECONDS,
              'final_budget_seconds': FINAL_SECONDS, 'serial_byte_budget': MAX_SERIAL_BYTES,
              'serial_line_byte_budget': MAX_LINE_BYTES}
    monitor = None
    try:
        with tempfile.TemporaryDirectory(prefix='genos-pressure-vm-') as temporary:
            qmp_path = Path(temporary) / 'qmp.sock'
            serial_path = Path(temporary) / 'serial.sock'
            profile = load_profile(root)
            args = qemu_args(root=root) + [
                '-drive', f'if=pflash,format=raw,readonly=on,file={firmware_path()}',
                '-drive', profile['boot_drive'] + ',file=build/genos.img',
                '-device', profile['storage_controller'],
                '-drive', 'if=none,id=genos-data,format=raw,file=build/genos-data.img',
                '-device', profile['storage_device'],
                '-net', 'none', '-display', 'none', '-monitor', 'none', '-S', '-no-reboot',
                '-qmp', f'unix:{qmp_path},server=on,wait=off',
                '-chardev', f'socket,id=pressure,path={serial_path},server=on,wait=off',
                '-serial', 'chardev:pressure']
            (evidence / 'qemu-command.json').write_text(json.dumps(args, indent=2) + '\n')
            with (evidence / 'qemu.log').open('w') as output:
                process = subprocess.Popen(args, cwd=root, stdout=output, stderr=subprocess.STDOUT)
                try:
                    deadline = window.started + STARTUP_SECONDS
                    with connect_qmp(qmp_path, process, deadline) as connection, \
                         connect_qmp(serial_path, process, deadline) as serial, \
                         (evidence / 'qmp-received.jsonl').open('wb') as received, \
                         (evidence / 'qmp-sent.jsonl').open('wb') as sent, \
                         (evidence / 'serial.log').open('wb') as transcript:
                        monitor = QmpMonitor(connection, received, sent)
                        monitor.start(deadline)
                        serial.settimeout(.1)
                        while window.complete is None:
                            now = time.monotonic()
                            if process.poll() is not None:
                                raise RuntimeError('QEMU exited during pressure run')
                            window.check_deadline(now)
                            if window.stop_due(now):
                                serial.sendall(b'Q')
                                window.stopped = time.monotonic()
                            try:
                                data = serial.recv(65536)
                            except socket.timeout:
                                continue
                            if not data:
                                raise RuntimeError('serial disconnected during pressure run')
                            # Retain the offending bounded chunk as failure evidence.
                            transcript.write(data)
                            transcript.flush()
                            window.feed(data, time.monotonic())
                        if window.pending:
                            raise ValueError('truncated serial record after completion')
                        deadline = time.monotonic() + FINAL_SECONDS
                        wire = (json.dumps({'execute': 'query-status', 'id': STATUS_ID}) + '\n').encode()
                        sent.write(wire); sent.flush()
                        connection.settimeout(1)
                        connection.sendall(wire)
                        while True:
                            reply = monitor.read(deadline)
                            if reply is None:
                                raise RuntimeError('QMP disconnected before final status')
                            if 'event' not in reply:
                                break
                        while b'\n' in monitor.pending:
                            monitor.read(deadline)
                        validate_qmp(monitor.messages)
                        try:
                            extra = serial.recv(65536)
                        except socket.timeout:
                            extra = b''
                        if extra:
                            transcript.write(extra); transcript.flush()
                            window.feed(extra, time.monotonic())
                            raise ValueError('serial continued after completion')
                        if process.poll() is not None:
                            raise RuntimeError('QEMU exited after pressure completion')
                        validate_serial((evidence / 'serial.log').read_text())
                        result['status'] = 'passed'
                finally:
                    stop_process(process)
    except BaseException as error:
        result.update(status='failed', failure=f'{type(error).__name__}: {error}')
        raise
    finally:
        result.update(serial_bytes=window.total,
                      actual_pressure_seconds=None if window.ready is None or window.stopped is None
                      else window.stopped - window.ready,
                      elapsed_seconds=time.monotonic() - window.started)
        if monitor is not None:
            (evidence / 'qmp.json').write_text(json.dumps(monitor.messages, indent=2) + '\n')
        (evidence / 'run.json').write_text(json.dumps(result, indent=2) + '\n')
    return result
