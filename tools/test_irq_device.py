#!/usr/bin/env python3
"""Real VirtIO used-ring completion under nested masking and terminal cancellation/reset.

Permanent queue/RX DMA claims remain retained; terminal reset retires the dynamic
TX page and clears its descriptor. No exact pending PIT edge or latency bound is
claimed. Device used-ring writes are not simulated.
"""
from __future__ import annotations
import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import time
from reference_vm import environment
from reference_vm import load_profile, qemu_args
from test_cpu_paging import STATUS_ID, validate_qmp
from test_kernel_elf import QmpMonitor, connect_qmp
from test_exception_entry import firmware_path, replace_once, require_clean_source

WINDOW = "IRQ_DEVICE_WINDOW phases=2 repeats=64 completion=hardware-used-ring"
LEGACY_RESULT = "IRQ_DEVICE_RESULT completions=128 cancelled=1 reset=observed busy=denied stale=denied dma=retained"
RESULT = "IRQ_DEVICE_RESULT completions=128 cancelled=1 reset=observed busy=denied stale=denied queue_dma=retained tx_page=reclaimed descriptor=cleared"
RETIREMENT = "FRAME_DEVICE_RETIRED device=virtio-tx reset=true reclaimed=true"
PHASE = re.compile(r"^IRQ_DEVICE_PHASE enabled=([01]) completions=64 masked_irqs=0 delivered=(\d+) device_irqs=progress ownership=preserved$")
PROBE = r'''
static IRQ_DEVICE_CANCEL: AtomicBool = AtomicBool::new(false);
impl VirtioNet {
    fn irq_device_probe(&mut self) {
        serial::println("IRQ_DEVICE_WINDOW phases=2 repeats=64 completion=hardware-used-ring");
        for enabled in [true, false] {
            if enabled { arch::enable_interrupts(); } else { arch::disable_interrupts(); }
            let start = crate::interrupts::hardware_ticks();
            let baseline = crate::memory::allocated_frames();
            let address = self.tx_buffer_address();
            assert!(self.has_tx_buffer());
            for _ in 0..64 {
                let used = self.tx.used_index();
                let (ticks, epoch) = arch::without_interrupts(|| {
                    let ticks = crate::interrupts::hardware_ticks();
                    let epoch = VIRTIO_INTERRUPT_EPOCH.load(Ordering::Acquire);
                    arch::without_interrupts(|| assert!(self.transmit(&[0xff; 60])));
                    assert!(!arch::interrupts_enabled());
                    assert_eq!(crate::interrupts::hardware_ticks(), ticks);
                    (ticks, epoch)
                });
                assert_eq!(arch::interrupts_enabled(), enabled);
                assert_eq!(self.tx.used_index(), used.wrapping_add(1));
                assert!(!self.tx.is_quarantined());
                assert!(self.has_tx_buffer());
                assert_eq!(self.tx_buffer_address(), address);
                assert_eq!(crate::memory::allocated_frames(), baseline);
                arch::enable_interrupts();
                let mut progressed = false;
                for _ in 0..100_000_000 {
                    if crate::interrupts::hardware_ticks() > ticks
                        && VIRTIO_INTERRUPT_EPOCH.load(Ordering::Acquire) != epoch { progressed = true; break; }
                    core::hint::spin_loop();
                }
                assert!(progressed);
                if !enabled { arch::disable_interrupts(); }
            }
            serial::print("IRQ_DEVICE_PHASE enabled=");
            serial::print_u64(u64::from(enabled));
            serial::print(" completions=64 masked_irqs=0 delivered=");
            serial::print_u64(crate::interrupts::hardware_ticks().saturating_sub(start));
            serial::println(" device_irqs=progress ownership=preserved");
        }
        IRQ_DEVICE_CANCEL.store(true, Ordering::Relaxed);
        arch::without_interrupts(|| {
            arch::without_interrupts(|| { let _ = self.transmit(&[0xff; 60]); });
        });
        panic!("terminal DMA schedule returned");
    }

    fn irq_device_after_notify(&mut self) {
        assert!(!arch::interrupts_enabled());
        let ticks = crate::interrupts::hardware_ticks();
        let epoch = VIRTIO_INTERRUPT_EPOCH.load(Ordering::Acquire);
        assert!(matches!(self.tx.begin(), Err(kernel::tx_queue::TxError::Busy)));
        let memory = self.dma.as_mut_ptr();
        // SAFETY: the driver retains its exclusive permanent claim. Only the
        // device-owned used index is observed; no device-written bytes are
        // borrowed or mutated and the DMA allocation remains live.
        let mut completed = false;
        for _ in 0..100_000_000 {
            let used = unsafe { read_volatile(addr_of!((*memory).tx_queue.used.index)) };
            fence(Ordering::Acquire);
            if used == self.tx.used_index().wrapping_add(1) { completed = true; break; }
            core::hint::spin_loop();
        }
        assert!(completed);
        assert_eq!(crate::interrupts::hardware_ticks(), ticks);
        assert_eq!(VIRTIO_INTERRUPT_EPOCH.load(Ordering::Acquire), epoch);
        if !IRQ_DEVICE_CANCEL.load(Ordering::Relaxed) { return; }
        let retired = self.tx.used_index();
        self.tx.quarantine();
        let common = self.common;
        let allocated = crate::memory::allocated_frames();
        assert!(self.has_tx_buffer());
        assert!(self.stop_with(&mut PciCommonConfig(common), VIRTIO_RESET_POLL_LIMIT));
        assert_eq!(crate::memory::allocated_frames().checked_add(1), Some(allocated));
        assert!(!self.has_tx_buffer());
        assert!(self.power_stop == Some(true) && !self.ready);
        assert!(VIRTIO_DMA.try_claim().is_err());
        assert!(self.tx.complete(retired.wrapping_add(1), 0).is_err());
        assert_eq!(self.tx.used_index(), retired);
        // SAFETY: reset retired device access; only the still-live permanent
        // queue allocation is sampled. Never read the reclaimed dynamic TX page.
        assert_eq!(unsafe { read_volatile(addr_of!((*memory).tx_queue.descriptors[0])) }, VirtqDescriptor::empty());
        let retired_allocated = crate::memory::allocated_frames();
        let available = unsafe { read_volatile(addr_of!((*memory).tx_queue.available.index)) };
        for _ in 0..16 {
            assert!(!self.transmit(&[0x77; 60]));
            assert!(self.stop_with(&mut PciCommonConfig(common), VIRTIO_RESET_POLL_LIMIT));
            assert!(VIRTIO_DMA.try_claim().is_err());
            assert!(!self.has_tx_buffer());
            assert_eq!(crate::memory::allocated_frames(), retired_allocated);
            assert_eq!(unsafe { read_volatile(addr_of!((*memory).tx_queue.descriptors[0])) }, VirtqDescriptor::empty());
            assert_eq!(unsafe { read_volatile(addr_of!((*memory).tx_queue.available.index)) }, available);
        }
        arch::enable_interrupts();
        let mut progressed = false;
        for _ in 0..100_000_000 {
            if crate::interrupts::hardware_ticks() > ticks { progressed = true; break; }
            core::hint::spin_loop();
        }
        assert!(progressed);
        serial::println("IRQ_DEVICE_RESULT completions=128 cancelled=1 reset=observed busy=denied stale=denied queue_dma=retained tx_page=reclaimed descriptor=cleared");
        arch::halt_loop();
    }
}
'''


def patch_fixture(root: Path) -> str:
    name = "kernel/src/network_device.rs"
    path = root / name
    before = path.read_text()
    if "IRQ_DEVICE_" in before:
        raise ValueError("device fixture already installed")
    after = replace_once(before, "            *self = Self::Virtio(virtio);\n            return true;", "            virtio.irq_device_probe();\n            *self = Self::Virtio(virtio);\n            return true;")
    after = replace_once(after, "            Self::notify(self.tx_notify, VIRTIO_TX_QUEUE);", "            Self::notify(self.tx_notify, VIRTIO_TX_QUEUE);\n            self.irq_device_after_notify();")
    after += PROBE
    path.write_text(after)
    return "".join(difflib.unified_diff(before.splitlines(True), after.splitlines(True), fromfile="a/" + name, tofile="b/" + name))


def validate_log(log: str, *, allow_legacy: bool = False) -> None:
    lines = log.replace("\r", "").splitlines()
    phases = [PHASE.fullmatch(line) for line in lines if "IRQ_DEVICE_PHASE" in line]
    if (len(phases) != 2 or any(match is None for match in phases)
            or [match.group(1) for match in phases] != ["1", "0"]
            or any(int(match.group(2)) < 64 for match in phases)):
        raise ValueError("missing/invalid completion, masking, IF or progress proof")
    results = [line for line in lines if "IRQ_DEVICE_RESULT" in line]
    if len(results) != 1 or results[0] not in ((RESULT, LEGACY_RESULT) if allow_legacy else (RESULT,)):
        raise ValueError("missing, duplicate or invalid terminal ownership proof")
    result = results[0]
    # Explicitly replay historical permanent-TX campaigns without relabeling
    # their evidence as validation of the current dynamic-TX retirement path.
    retirement = [RETIREMENT] if result == RESULT else []
    proofs = ["BOOT_MODE validation", "BOOT_MEMORY_MAP_VALIDATED", "IRQ_HARDWARE_ON",
              "VIRTIO_NET_MSIX_READY vector=48 queues=rx,tx", "VIRTIO_NET_QUEUES_READY rx=8 tx=8 layout=split",
              WINDOW, *[match.group(0) for match in phases], *retirement, result]
    if any(lines.count(proof) != 1 for proof in proofs):
        raise ValueError("missing, embedded or duplicate proof")
    if [lines.index(proof) for proof in proofs] != sorted(lines.index(proof) for proof in proofs):
        raise ValueError("reordered proof")
    if lines[lines.index(result) + 1:]:
        raise ValueError("continued after terminal proof")
    for line in lines:
        if "EXCEPTION" in line and line not in {
                "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
                "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated"}:
            raise ValueError("unexpected exception record")
        if "IRQ_DEVICE_" in line and line not in proofs:
            raise ValueError("extra device proof")
        if any(token in line for token in ("_FAILED", "PANIC", "USER_FAULT", "_REJECTED", "GENOS_READY", "EXCEPTION_FRAME", "EXCEPTION_TERMINAL", "EXCEPTION_FATAL", "TX_TIMEOUT", "INVALID_COMPLETION")):
            raise ValueError("fault, timeout, invalid completion or continued boot")


def boot(root: Path, evidence: Path, timeout: int, *, halt_marker: str = RESULT,
         validate_serial=validate_log) -> None:
    serial = evidence / 'serial.log'
    with tempfile.TemporaryDirectory(prefix='genos-device-qmp-') as temporary:
        channel = Path(temporary) / 'monitor.sock'
        args = qemu_args(root=root) + [
            '-drive', f'if=pflash,format=raw,readonly=on,file={firmware_path()}',
            '-drive', load_profile(root)['boot_drive'] + ',file=build/genos.img', '-netdev', load_profile(root)['network_backend'],
            '-device', load_profile(root)['network_device'],
            '-display', 'none', '-monitor', 'none', '-serial', f'file:{serial}', '-S',
            '-qmp', f'unix:{channel},server=on,wait=off', '-no-reboot']
        (evidence / 'qemu-command.json').write_text(json.dumps(args, indent=2) + '\n')
        with (evidence / 'qemu.log').open('w') as output:
            process = subprocess.Popen(args, cwd=root, stdout=output, stderr=subprocess.STDOUT)
            try:
                deadline = time.monotonic() + timeout
                with connect_qmp(channel, process, deadline) as connection, \
                     (evidence / 'qmp-received.jsonl').open('wb') as received, \
                     (evidence / 'qmp-sent.jsonl').open('wb') as sent:
                    monitor = QmpMonitor(connection, received, sent)
                    try:
                        monitor.start(deadline)
                        while time.monotonic() < deadline:
                            if process.poll() is not None:
                                raise RuntimeError('QEMU reset/exited before terminal device proof')
                            log = serial.read_text(errors='replace') if serial.exists() else ''
                            if halt_marker in log:
                                time.sleep(.5)
                                if process.poll() is not None:
                                    raise RuntimeError('QEMU exited after terminal device proof')
                                wire = (json.dumps({'execute': 'query-status', 'id': STATUS_ID}) + '\n').encode()
                                sent.write(wire); sent.flush()
                                connection.settimeout(min(1.0, max(.001, deadline - time.monotonic())))
                                connection.sendall(wire)
                                while True:
                                    reply = monitor.read(deadline)
                                    if reply is None:
                                        raise RuntimeError('QMP disconnected before status response')
                                    if 'event' in reply:
                                        continue
                                    if reply.get('id') != STATUS_ID:
                                        raise ValueError('unexpected QMP status response identity')
                                    break
                                while b'\n' in monitor.pending:
                                    monitor.read(deadline)
                                validate_qmp(monitor.messages)
                                validate_serial(serial.read_text(errors='replace'))
                                if process.poll() is not None:
                                    raise RuntimeError('QEMU exited during final containment checks')
                                return
                            if 'KERNEL PANIC' in log or '_FAILED' in log or 'GENOS_READY' in log:
                                raise RuntimeError('guest faulted or continued before terminal device proof')
                            time.sleep(.05)
                        raise TimeoutError('no completed device proof within declared deadline')
                    finally:
                        (evidence / 'qmp.json').write_text(json.dumps(monitor.messages, indent=2) + '\n')
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill(); process.wait()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--timeout", type=int, default=90)
    options = parser.parse_args()
    if options.timeout <= 0:
        parser.error("positive timeout required")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=source)
    evidence = source / "build/irq-device-evidence" / str(time.time_ns())
    evidence.mkdir(parents=True)
    manifest = {"status": "incomplete", "commit": commit, "source_clean": True,
                "archive_sha256": hashlib.sha256(archive).hexdigest(), "scope": __doc__}
    try:
        manifest.update(environment(firmware_path(), source))
        with tempfile.TemporaryDirectory(prefix="genos-irq-device-") as temporary:
            root = Path(temporary) / "source"
            root.mkdir()
            with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tree:
                tree.extractall(root, filter="data")
            fixture = patch_fixture(root)
            (evidence / "fixture.patch").write_text(fixture)
            manifest["fixture_sha256"] = hashlib.sha256(fixture.encode()).hexdigest()
            with (evidence / "build.log").open("w") as output:
                subprocess.run(["cargo", "xtask", "build-test"], cwd=root, stdout=output,
                               stderr=subprocess.STDOUT, check=True, timeout=600)
            manifest["image_sha256"] = hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest()
            boot(root, evidence, options.timeout, halt_marker=RESULT, validate_serial=validate_log)
        manifest["status"] = "passed"
    except BaseException as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        manifest["files_sha256"] = {str(path.relative_to(evidence)): hashlib.sha256(path.read_bytes()).hexdigest()
                                    for path in sorted(evidence.rglob("*")) if path.is_file()}
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"IRQ_DEVICE_OK evidence={evidence}")


if __name__ == "__main__":
    main()
