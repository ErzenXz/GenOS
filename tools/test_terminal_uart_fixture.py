"""Negative observations and exact production-loop scope for UART exhaustion."""
from pathlib import Path
import unittest

from terminal_uart_fixture import BYTE_ROUTINE, STOP_ROUTINE, patch_assembly, validate_registers


STOP = 0x100000
REGISTERS = '''CPU#0
RAX=0000000000000000 RCX=0000000000000000
R12=000000000000000e R15=0000000000000020
RIP=0000000000100002 RFL=00000002 HLT=1
'''


class TerminalUartFixtureTests(unittest.TestCase):
    def test_exhausted_terminal_observation(self):
        validate_registers(REGISTERS, STOP)

    def test_missing_duplicate_malformed_and_wrong_registers_fail(self):
        fields = ['HLT=1', 'RIP=0000000000100002', 'RCX=0000000000000000',
                  'R12=000000000000000e', 'R15=0000000000000020']
        for field in fields:
            name = field.split('=')[0]
            wrong = name + ('=0' if name == 'HLT' else '=ffffffffffffffff')
            for bad in [REGISTERS.replace(field, ''), REGISTERS + field + '\n',
                        REGISTERS + name + '=malformed\n', REGISTERS.replace(field, wrong),
                        REGISTERS.replace(field, 'forged-' + field),
                        REGISTERS.replace(field, field + 'extra')]:
                with self.subTest(field=field, bad=bad), self.assertRaises(ValueError):
                    validate_registers(bad, STOP)

    def test_halt_must_follow_cli_and_hlt_at_the_published_stop(self):
        for address in [STOP, STOP + 1, STOP + 3]:
            with self.subTest(address=address), self.assertRaises(ValueError):
                validate_registers(REGISTERS.replace('0000000000100002', f'{address:016x}'), STOP)
        for stop in [0, -1, (1 << 64) - 2, '100000']:
            with self.subTest(stop=stop), self.assertRaises(ValueError):
                validate_registers(REGISTERS, stop)

    def test_fixture_changes_only_busy_status_and_stop_visibility(self):
        source = (Path(__file__).resolve().parents[1] / 'kernel/src/entry_guard.S').read_text()
        result = patch_assembly(source)
        self.assertEqual(result.replace('    and al, 0xdf\n', '').replace(
            '.global genos_terminal_stop\n', ''), source)
        self.assertEqual(result.count('    and al, 0xdf\n'), 1)
        self.assertIn('    in al, dx\n    and al, 0xdf\n    test al, 0x20', result)
        self.assertIn('    mov ecx, 65536\n', result)
        self.assertIn(STOP_ROUTINE, result)

    def test_changed_missing_duplicate_or_already_patched_assembly_fails(self):
        source = BYTE_ROUTINE + STOP_ROUTINE
        for bad in [source.replace('65536', '65535'), source.replace('    loop 1b\n', ''),
                    source.replace(STOP_ROUTINE, ''), source + BYTE_ROUTINE,
                    source + STOP_ROUTINE, patch_assembly(source)]:
            with self.subTest(source=bad), self.assertRaises(ValueError):
                patch_assembly(bad)


if __name__ == '__main__':
    unittest.main()
