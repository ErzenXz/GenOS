"""Explicit terminal UART exhaustion fixture and QEMU register observation."""
import re


BYTE_ROUTINE = '''genos_terminal_byte:
    mov r8b, al
    mov ecx, 65536
    mov edx, 0x3fd
1:
    in al, dx
    test al, 0x20
    jnz 2f
    loop 1b
    jmp genos_terminal_stop
2:
    mov edx, 0x3f8
    mov al, r8b
    out dx, al
    ret
'''
STOP_ROUTINE = '''genos_terminal_stop:
    cli
    hlt
    jmp genos_terminal_stop
'''


def patch_assembly(text: str) -> str:
    """Retain real port reads and the production loop, forcing THRE busy."""
    if (text.count(BYTE_ROUTINE) != 1 or text.count(STOP_ROUTINE) != 1
            or '.global genos_terminal_stop' in text):
        raise ValueError('terminal UART fixture requires exact production routines')
    busy = BYTE_ROUTINE.replace('    in al, dx\n', '    in al, dx\n    and al, 0xdf\n')
    return text.replace(BYTE_ROUTINE, busy).replace(
        STOP_ROUTINE, '.global genos_terminal_stop\n' + STOP_ROUTINE)


def validate_registers(text: str, stop: int) -> None:
    """Require a halted exhausted nested #PF/IRQ path, not mere VM liveness."""
    if not isinstance(stop, int) or not 0 < stop <= (1 << 64) - 3:
        raise ValueError('invalid terminal stop address')
    expected = {'HLT': 1, 'RIP': stop + 2, 'RCX': 0, 'R12': 14, 'R15': 32}
    for name, value in expected.items():
        # Count field names separately so malformed duplicates cannot disappear
        # from a regex that accepts only well-formed values.
        if len(re.findall(r'\b' + name + '=', text)) != 1:
            raise ValueError('missing or duplicate terminal register: ' + name)
        pattern = (r'(?<!\S)' + name + r'=(\d)(?=\s|$)' if name == 'HLT'
                   else r'(?<!\S)' + name + r'=([0-9a-fA-F]{16})(?=\s|$)')
        match = re.search(pattern, text)
        if match is None or int(match[1], 10 if name == 'HLT' else 16) != value:
            raise ValueError('incorrect terminal register: ' + name)
