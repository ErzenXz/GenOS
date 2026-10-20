"""Host tests of fault identity, stack lifetime, return sites and fixture scope."""
from pathlib import Path
import re
import shutil
from tempfile import TemporaryDirectory
import unittest

from test_exception_harness import valid_log as exception_log
from test_fault_containment import BAD_ADDRESS, BORROW_HALT, CASES, NESTED, READY, RETURNS, SOFTWARE_KERNEL, SOFTWARE_USER, UART_EXHAUSTION, TRANSITIONS, TRANSITION_EDGES, patch_transition, validate_transition_registers, patch_fixture, validate_log
from terminal_uart_fixture import patch_assembly
from test_stack_guards import STACK_SIZES


def valid_log(case):
    lines = ['CPU_MACHINE_CHECK_READY available=1 policy=halt', READY,
             'KERNEL_STACK_GUARDS_READY stacks=7 guards=14 bytes=4096', 'IDT_READONLY_READY']
    regions = {}
    address = 0x100000
    for name, size in STACK_SIZES.items():
        lower, usable, top, end = address, address + 4096, address + 4096 + size, address + 8192 + size
        regions[name] = (lower, usable, top, end)
        lines += [f'STACK_GUARD_REGION name={name} lower=0x{lower:x} usable=0x{usable:x} top=0x{top:x} end=0x{end:x}']
        address = end
    if case in TRANSITIONS:
        lines += ['ENTRY_TRANSITION_SITE rip=0x400000']
    if case in RETURNS:
        lines += ['ENTRY_RETURN_SITE rip=0x400000']
    if case == UART_EXHAUSTION:
        lines += ['ENTRY_TERMINAL_STOP rip=0x400000']
    lines += [f'ENTRY_CASE_ARMED case={case}']
    if case == UART_EXHAUSTION:
        lines += [f'ENTRY_WINDOW case={case}']
    elif case == 'syscall-borrow':
        lines += ['ENTRY_WINDOW case=syscall-borrow', BORROW_HALT]
    elif case in NESTED or case in TRANSITIONS and case not in TRANSITION_EDGES or case == 'double-fault':
        if case in {'exception-pf', 'mce-gp', 'nmi-iret', 'nmi-reentry'}:
            parent = NESTED[case][1]
            outer = exception_log('user' if case == 'exception-pf' else 'kernel', vector=parent, error=6 if parent == 14 else 0, cr2=0x40000000b000 if parent == 14 else 0)
            lines += [line for line in outer.splitlines() if line.startswith('EXCEPTION_FRAME')]
        if case in NESTED:
            lines += [f'ENTRY_WINDOW case={case}']
        if case == 'nmi-reentry':
            lines += ['ENTRY_NMI_UNBLOCKED']
        identities = [(2, 32, 0)] if case in TRANSITIONS else [NESTED[case][:3]] if case in NESTED else [(8, 255, 0)]
        if case == 'nmi-iret':
            identities += [(2, 2, 0)]
        for vector, parent, error in identities:
            stack = 'double-fault'
            if case in TRANSITIONS:
                phase, count = TRANSITIONS[case]
                stack = 'double-fault' if (count >= 3 if phase == 'claim' else count < 3) else 'nmi'
            pointer = regions[stack][2] - 176
            source = 'irq' if case in TRANSITIONS else NESTED[case][3] if case in NESTED else 'boot'
            rsp = regions[source][1] + 1024
            kind = 'double-fault' if case == 'double-fault' else 'nested'
            rip = 0x400002 if case in TRANSITIONS else 0x400000
            lines += [f'EXCEPTION_TERMINAL kind={kind} vector=0x{vector:x} parent=0x{parent:x} error=0x{error:x}'
                      f' rip=0x{rip:x} cs=0x8 rsp=0x{rsp:x} cr2=0x{BAD_ADDRESS if vector == 14 else 0:x} frame=0x{pointer:x}',
                      'EXCEPTION_TERMINAL_HALT']
    elif case in RETURNS or case in TRANSITION_EDGES or case in {'nmi-idle', 'mce-idle'}:
        vector, error = RETURNS.get(case, (2 if case == 'nmi-idle' or case in TRANSITION_EDGES else 18, 0))
        frame_log = exception_log('kernel', vector, error)
        if case.startswith(('syscall-', 'irq-')) or case in TRANSITION_EDGES:
            frame_log = frame_log.replace('ss=0x10', 'ss=0x0')
        if case in TRANSITION_EDGES:
            frame_log = frame_log.replace('rip=0x400000', 'rip=0x400002')
            frame_log = re.sub(r'rsp=0x[0-9a-f]+', f'rsp=0x{regions["irq"][1] + 1024:x}', frame_log)
        lines += [line for line in frame_log.splitlines() if line.startswith('EXCEPTION_FRAME') or line == 'EXCEPTION_FATAL_HALT']
    elif case in SOFTWARE_KERNEL:
        lines += ['USER_RETURN_REJECTED origin=kernel policy=halt']
    else:
        lines += ['USER_RETURN_REJECTED origin=user policy=terminate']
        lines += [line for line in exception_log('user', 13).splitlines() if line != 'EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated' and not line.startswith('EXCEPTION_FRAME')]
    return '\n'.join(lines) + '\n'


class ContainmentHarnessTests(unittest.TestCase):
    def test_all_fault_return_borrow_and_uart_contracts(self):
        self.assertEqual(len(CASES), 40)
        self.assertEqual(len(set(CASES)), 40)
        for case in CASES:
            with self.subTest(case=case):
                validate_log(valid_log(case), case)

    def test_missing_duplicate_forged_and_reordered_records_fail(self):
        for case in CASES:
            good = valid_log(case)
            for line in good.splitlines():
                for bad in [good.replace(line + '\n', ''), good + line + '\n', good.replace(line, 'forged ' + line)]:
                    with self.subTest(case=case, line=line), self.assertRaises(ValueError):
                        validate_log(bad, case)
            with self.subTest(case=case), self.assertRaises(ValueError):
                validate_log('\n'.join(reversed(good.splitlines())), case)

    def test_terminal_frame_must_use_reserved_stack_and_exact_fault(self):
        for case in [*NESTED, *(set(TRANSITIONS) - TRANSITION_EDGES), 'double-fault']:
            good = valid_log(case)
            for bad in [good.replace('cs=0x8', 'cs=0x33'),
                        re.sub(r'frame=0x[0-9a-f]+', 'frame=0x1', good),
                        good.replace('parent=0x', 'parent=0x1'),
                        good.replace('error=0x', 'error=0x1'),
                        good + 'GENOS_READY\n', good + 'EXCEPTION_FATAL_HALT\n']:
                with self.subTest(case=case), self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_appended_malformed_or_forged_reserved_records_fail(self):
        prefixes = ('CPU_MACHINE_CHECK_READY', 'EXCEPTION_NESTING_READY', 'KERNEL_STACK_GUARDS_READY',
                    'IDT_READONLY_READY', 'STACK_GUARD_REGION', 'ENTRY_CASE_ARMED', 'ENTRY_WINDOW',
                    'ENTRY_RETURN_SITE', 'ENTRY_TRANSITION_SITE', 'ENTRY_TERMINAL_STOP', 'ENTRY_NMI_UNBLOCKED', 'EXCEPTION_FRAME', 'EXCEPTION_TERMINAL',
                    'EXCEPTION_FATAL_HALT', 'USER_RETURN_REJECTED', 'CPU_LOCAL_ACCESS_REJECTED',
                    'USER_FAULT_TERMINATED')
        for case in CASES:
            good = valid_log(case)
            records = [line for line in good.splitlines() if line.startswith(prefixes)]
            for record in records:
                for extra in ['forged ' + record, record + ' extra=true', record.split()[0] + ' malformed']:
                    with self.subTest(case=case, extra=extra), self.assertRaises(ValueError):
                        validate_log(good + extra + '\n', case)

    def test_software_denials_reject_appended_cpu_halts(self):
        for case in [*SOFTWARE_KERNEL, *SOFTWARE_USER, 'syscall-borrow', UART_EXHAUSTION]:
            for extra in ['EXCEPTION_FATAL_HALT', 'EXCEPTION_TERMINAL_HALT', 'EXCEPTION_FRAME malformed']:
                with self.subTest(case=case, extra=extra), self.assertRaises(ValueError):
                    validate_log(valid_log(case) + extra + '\n', case)

    def test_case_rejects_another_cases_window(self):
        for case in CASES:
            other = 'irq-mce' if case == 'irq-nmi' else 'irq-nmi'
            with self.subTest(case=case), self.assertRaises(ValueError):
                validate_log(valid_log(case) + f'ENTRY_WINDOW case={other}\n', case)

    def test_probe_return_record_never_counts_as_containment(self):
        for case in CASES:
            for extra in ['ENTRY_PROBE_RETURNED', 'forged ENTRY_PROBE_RETURNED', 'ENTRY_PROBE_RETURNED extra=true']:
                with self.subTest(case=case, extra=extra), self.assertRaises(ValueError):
                    validate_log(valid_log(case) + extra + '\n', case)

    def test_return_fault_must_be_at_the_iret_instruction(self):
        for case in RETURNS:
            good = valid_log(case)
            with self.subTest(case=case), self.assertRaises(ValueError):
                validate_log(good.replace('ENTRY_RETURN_SITE rip=0x400000', 'ENTRY_RETURN_SITE rip=0x400001'), case)

    def test_interrupt_return_fault_has_exact_null_kernel_ss(self):
        for case in ['syscall-cs', 'irq-cs', 'syscall-ss', 'irq-ss']:
            with self.subTest(case=case), self.assertRaises(ValueError):
                validate_log(valid_log(case).replace('ss=0x0', 'ss=0x10'), case)

    def test_software_denial_never_counts_as_a_cpu_exception(self):
        for case in [*SOFTWARE_USER, 'syscall-borrow', *SOFTWARE_KERNEL, UART_EXHAUSTION]:
            with self.subTest(case=case), self.assertRaises(ValueError):
                validate_log(valid_log(case) + exception_log('kernel'), case)

    def test_borrow_denial_requires_exact_unique_window_and_halt(self):
        good = valid_log('syscall-borrow')
        for extra in ['forged ' + BORROW_HALT, BORROW_HALT + ' extra=true',
                      'ENTRY_PROBE_RETURNED', 'GENOS_READY', 'USERMODE_READY',
                      'EXCEPTION_FRAME malformed', 'EXCEPTION_TERMINAL_HALT']:
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                validate_log(good + extra + '\n', 'syscall-borrow')
        with self.assertRaises(ValueError):
            validate_log(good.replace('ENTRY_WINDOW case=syscall-borrow\n' + BORROW_HALT,
                                      BORROW_HALT + '\nENTRY_WINDOW case=syscall-borrow'), 'syscall-borrow')

    def test_transition_registers_reject_missing_duplicate_wrong_and_malformed(self):
        for case, (phase, count) in TRANSITIONS.items():
            remaining = 5 if count == 0 else 6 - count
            good = f'HLT=1 RIP=0000000000400002 RCX={remaining:016x}\n'
            validate_transition_registers(good, 0x400000, case)
            for bad in [good.replace('HLT=1', 'HLT=0'), good.replace('400002', '400003'),
                        good + good, good.replace('HLT', 'RDX')]:
                with self.subTest(case=case, bad=bad), self.assertRaises(ValueError):
                    validate_transition_registers(bad, 0x400000, case)

    def test_transition_requires_exact_barrier_and_slot_dependent_stack(self):
        for case in set(TRANSITIONS) - TRANSITION_EDGES:
            good = valid_log(case)
            geometry = {name: int(top, 16) for name, top in re.findall(r'STACK_GUARD_REGION name=([a-z-]+).*? top=0x([0-9a-f]+)', good)}
            phase, count = TRANSITIONS[case]
            wrong_stack = 'nmi' if (count >= 3 if phase == 'claim' else count < 3) else 'double-fault'
            for bad in [re.sub(r'frame=0x[0-9a-f]+', f'frame=0x{geometry[wrong_stack] - 176:x}', good),
                        good.replace('rip=0x400002', 'rip=0x400003'),
                        re.sub(r'rsp=0x[0-9a-f]+', 'rsp=0x1', good),
                        good.replace('ENTRY_TRANSITION_SITE rip=0x400000', 'ENTRY_TRANSITION_SITE rip=0x400001')]:
                with self.subTest(case=case), self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_fixture_keeps_production_guard_and_policy_intact(self):
        source = Path(__file__).resolve().parents[1]
        names = ['kernel/src/main.rs', 'kernel/src/userspace.rs', 'kernel/src/userspace_syscall.rs',
                 'kernel/src/userspace_entry.rs', 'kernel/src/userspace_state.rs',
                 'kernel/src/userspace_image.rs', 'kernel/src/userspace_lifecycle.rs', 'kernel/src/cpu_context.rs', 'kernel/src/interrupts.rs',
                 'kernel/src/interrupt_entry.S', 'kernel/src/entry_guard.S', 'userspace/init/src/main.rs']
        for case in CASES:
            with self.subTest(case=case), TemporaryDirectory() as temporary:
                root = Path(temporary)
                for name in names:
                    path = root / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(source / name, path)
                fixture = patch_fixture(root, case)
                self.assertTrue(fixture)
                for name in ('userspace_state.rs', 'userspace_image.rs', 'userspace_lifecycle.rs'):
                    self.assertEqual((root / 'kernel/src' / name).read_text(),
                                     (source / 'kernel/src' / name).read_text())
                syscall = (root / 'kernel/src/userspace_syscall.rs').read_text()
                original_syscall = (source / 'kernel/src/userspace_syscall.rs').read_text()
                if case == 'syscall-borrow':
                    self.assertIn('ENTRY_WINDOW case=syscall-borrow', syscall)
                    self.assertIn('if !valid_user_frame(frame, process)', syscall)
                else:
                    self.assertEqual(syscall, original_syscall)
                entry = (root / 'kernel/src/userspace_entry.rs').read_text()
                original_entry = (source / 'kernel/src/userspace_entry.rs').read_text()
                if case.startswith(('initial-', 'syscall-')) and case in RETURNS:
                    self.assertIn('.global genos_probe_iret', entry)
                    self.assertIn('genos_entry_release', entry)
                else:
                    self.assertEqual(entry, original_entry)
                guard = (source / 'kernel/src/entry_guard.S').read_text()
                self.assertEqual((root / 'kernel/src/entry_guard.S').read_text(),
                                 patch_assembly(guard) if case == UART_EXHAUSTION else patch_transition(guard, case) if case in TRANSITIONS else guard)
                self.assertNotIn('fn valid_return_context', fixture)
                self.assertNotIn('pub const fn valid_return', fixture)
                self.assertNotIn('kernel/src/scheduler.rs', fixture)
                self.assertNotIn('fn terminate_process_fault', fixture)
                self.assertNotIn('fn init_machine_check', fixture)
                if case not in TRANSITIONS:
                    self.assertNotIn('genos_entry_release:', fixture)
                self.assertNotIn('fn with_current_process', fixture)
                self.assertNotIn('context_slot.rs', fixture)


if __name__ == '__main__':
    unittest.main()
