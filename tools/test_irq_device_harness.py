"""Negative proof parsing and production-seam preservation for real DMA fixtures."""
from pathlib import Path
import tempfile
import unittest
from test_irq_device import WINDOW, RESULT, patch_fixture, validate_log


def good():
    return '\n'.join(['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED', 'IRQ_HARDWARE_ON',
        'VIRTIO_NET_MSIX_READY vector=48 queues=rx,tx',
        'VIRTIO_NET_QUEUES_READY rx=8 tx=8 layout=split', WINDOW,
        'IRQ_DEVICE_PHASE enabled=1 completions=64 masked_irqs=0 delivered=64 device_irqs=progress ownership=preserved',
        'IRQ_DEVICE_PHASE enabled=0 completions=64 masked_irqs=0 delivered=65 device_irqs=progress ownership=preserved', RESULT, ''])


class IrqDeviceHarnessTests(unittest.TestCase):
    def test_complete_proof(self):
        validate_log(good())

    def test_missing_duplicate_embedded_and_reordered_proofs_fail(self):
        for line in good().splitlines():
            for bad in (good().replace(line + '\n', ''), good() + line + '\n',
                        good().replace(line, 'embedded ' + line)):
                with self.subTest(line=line), self.assertRaises(ValueError):
                    validate_log(bad)
        with self.assertRaises(ValueError):
            validate_log('\n'.join(reversed(good().splitlines())))

    def test_masking_completion_cleanup_and_progress_required(self):
        for old, new in [('enabled=0', 'enabled=1'), ('delivered=64', 'delivered=63'),
                         ('completions=64', 'completions=63'), ('masked_irqs=0', 'masked_irqs=1'),
                         ('ownership=preserved', 'ownership=lost'), ('device_irqs=progress', 'device_irqs=stalled'), ('reset=observed', 'reset=unknown'),
                         ('stale=denied', 'stale=accepted'), ('busy=denied', 'busy=accepted'),
                         ('dma=retained', 'dma=freed')]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                validate_log(good().replace(old, new))
        for record in ['KERNEL PANIC', 'TX_TIMEOUT', 'EXCEPTION_FATAL_HALT', 'IRQ_DEVICE_UNKNOWN', 'continued']:
            with self.assertRaises(ValueError):
                validate_log(good() + record + '\n')
        with self.assertRaises(ValueError):
            validate_log(good().replace(WINDOW, WINDOW + '\nEXCEPTION_FRAME vector=13'))

    def test_fixture_preserves_real_dma_and_production_retirement(self):
        source = Path(__file__).resolve().parents[1]
        name = 'kernel/src/network_device.rs'
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path = root / name
            path.parent.mkdir(parents=True)
            original = (source / name).read_text()
            path.write_text(original)
            patch = patch_fixture(root)
            self.assertEqual([line for line in patch.splitlines() if line.startswith('+++ b/')], ['+++ b/' + name])
            result = path.read_text()
            for protected in ['Self::notify(self.tx_notify, VIRTIO_TX_QUEUE);',
                              'if self.tx.complete(used, element.id).is_err() {',
                              'self.power_stop = Some(reset);', 'fence(Ordering::Acquire);']:
                self.assertGreaterEqual(result.count(protected), original.count(protected))
            self.assertIn('self.irq_device_after_notify();', result)
            self.assertIn('VIRTIO_DMA.try_claim().is_err()', result)
            self.assertIn('self.tx.used_index(), used.wrapping_add(1)', result)
            self.assertIn('read_volatile(addr_of!((*memory).tx_queue.used.index))', result)
            with self.assertRaises(ValueError):
                patch_fixture(root)


if __name__ == '__main__':
    unittest.main()
