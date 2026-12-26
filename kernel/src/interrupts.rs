use core::arch::global_asm;
use core::sync::atomic::{AtomicU64, Ordering};

use kernel::exception::{pic_eoi_policy, process_local, ExceptionFrame};
use kernel::scoped_cell::ScopedCell;
use kernel::tick_clock::Clock;

use crate::{arch, input_hw, userspace};

const PIC1_COMMAND: u16 = 0x20;
const PIC1_DATA: u16 = 0x21;
const PIC2_COMMAND: u16 = 0xa0;
const PIC2_DATA: u16 = 0xa1;
const PIC_EOI: u8 = 0x20;
const PIC_READ_ISR: u8 = 0x0b;
const ENABLE_HARDWARE_INTERRUPTS: bool = true;

// Aliases name fields in the one admitted CPU record, not independent state.
// Existing adapters continue to own masking, execution scope and borrow checks.
static TICKS: &AtomicU64 = &crate::cpu::BSP.interrupts.ticks;
static CLOCK: &ScopedCell<Clock> = &crate::cpu::BSP.interrupts.clock;
static KEYBOARD_IRQS: &AtomicU64 = &crate::cpu::BSP.interrupts.keyboard_irqs;
static MOUSE_IRQS: &AtomicU64 = &crate::cpu::BSP.interrupts.mouse_irqs;
static NETWORK_IRQS: &AtomicU64 = &crate::cpu::BSP.interrupts.network_irqs;

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct InterruptStats {
    pub ticks: u64,
    pub keyboard_irqs: u64,
    pub mouse_irqs: u64,
    pub network_irqs: u64,
}

global_asm!(
    include_str!("interrupt_entry.S"),
    error_code_mask = const kernel::exception::ERROR_CODE_MASK,
    user_cs = const userspace::USER_CONTEXT_CS_OFFSET,
    exception_cs = const core::mem::offset_of!(ExceptionFrame, cs),
    exception_vector = const core::mem::offset_of!(ExceptionFrame, vector),
);

// SAFETY: callers have complete saved frames before claiming entry ownership.
// Boot supplies permanent, bounded TSS slots and disjoint guarded stack tops.
// Nested entries and #DF execute only fixed assembly reporting and never return
// to Rust; only one admitted BSP can access the guard/configuration.
global_asm!(
    include_str!("entry_guard.S"),
    config_slots = const core::mem::offset_of!(kernel::exception::EntryConfig, slots),
    config_tops = const core::mem::offset_of!(kernel::exception::EntryConfig, tops),
    config_terminal = const core::mem::offset_of!(kernel::exception::EntryConfig, terminal_top),
    cpu_arch = sym crate::cpu::BSP_ARCH,
    entry_config = const core::mem::offset_of!(crate::arch::Architecture, entry)
        + core::mem::offset_of!(kernel::cpu_entry::EntryState, config),
    entry_parent = const core::mem::offset_of!(crate::arch::Architecture, entry)
        + core::mem::offset_of!(kernel::cpu_entry::EntryState, parent),
    entry_active = const core::mem::offset_of!(crate::arch::Architecture, entry)
        + core::mem::offset_of!(kernel::cpu_entry::EntryState, active),
    exception_error = const core::mem::offset_of!(ExceptionFrame, error),
    user_rip = const userspace::USER_CONTEXT_RIP_OFFSET,
    user_cs = const userspace::USER_CONTEXT_CS_OFFSET,
    user_rsp = const userspace::USER_CONTEXT_RSP_OFFSET,
);

extern "C" {
    fn genos_irq0_stub();
    fn genos_irq1_stub();
    fn genos_irq12_stub();
    fn genos_irq48_stub();
    static genos_vector_table: [unsafe extern "C" fn(); 256];
}

pub fn vector_handler(vector: usize) -> unsafe extern "C" fn() {
    match vector {
        32 => return genos_irq0_stub,
        33 => return genos_irq1_stub,
        44 => return genos_irq12_stub,
        crate::network_device::VIRTIO_MSIX_VECTOR => return genos_irq48_stub,
        userspace::SYSCALL_VECTOR => return userspace::syscall_handler(),
        _ => {}
    }
    // SAFETY: the linked assembly emits exactly 256 immutable function pointers.
    // Array indexing checks the caller's vector before reading the table.
    unsafe { genos_vector_table[vector] }
}

pub fn init() {
    arch::disable_interrupts();
    if !arch::begin_interrupt_init() {
        crate::serial::println("INTERRUPT_INIT_REJECTED policy=halt");
        arch::halt_loop();
    }
    // SAFETY: the irreversible BSP phase claim admits controller setup once,
    // after the complete IDT was published by arch. IF is clear. No IDT writes
    // occur here; a failed setup retains its claim and cannot enable IRQs.
    unsafe {
        remap_pic();
        init_pit_100hz();
    }
    if !arch::finish_interrupt_init() {
        crate::serial::println("INTERRUPT_INIT_REJECTED policy=halt");
        arch::halt_loop();
    }
    crate::serial::println("EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated");
    crate::serial::println("IRQ_READY");
    crate::serial::println("INTERRUPT_PROFILE pic8259-pit-legacy network=msix");
}

pub fn enable() {
    if !arch::interrupts_ready() {
        arch::disable_interrupts();
        crate::serial::println("INTERRUPT_ENABLE_REJECTED policy=halt");
        arch::halt_loop();
    }
    if ENABLE_HARDWARE_INTERRUPTS {
        arch::enable_interrupts();
        crate::serial::println("IRQ_HARDWARE_ON");
    } else {
        crate::serial::println("IRQ_POLLING_SAFE_MODE");
    }
}

// One BSP owns the logical clock. Callbacks return owned values, never enable
// IRQs or dispatch, and retire the scoped borrow before caller IF is restored.
fn with_clock<R>(operation: impl for<'a> FnOnce(&'a mut Clock) -> R) -> R {
    arch::without_interrupts(|| {
        arch::with_execution_scope(kernel::execution_state::Scope::Clock, || {
            match CLOCK.try_with(operation) {
                Ok(value) => value,
                Err(_) => {
                    crate::serial::println("TICK_CLOCK_ACCESS_REJECTED policy=halt");
                    arch::halt_loop();
                }
            }
        })
    })
}

pub fn ticks() -> u64 {
    with_clock(|clock| clock.ticks())
}

pub fn poll_fallback_tick() -> u64 {
    with_clock(Clock::poll_fallback)
}

#[allow(dead_code)]
// Raw PIT deliveries for diagnostics and pending exchange preemption.
// Scheduler deadlines continue to use the logical clock.
pub fn hardware_ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

#[allow(dead_code)]
// Retained for the deferred graphical diagnostics surface.
pub fn stats() -> InterruptStats {
    InterruptStats {
        ticks: ticks(),
        keyboard_irqs: KEYBOARD_IRQS.load(Ordering::Relaxed),
        mouse_irqs: MOUSE_IRQS.load(Ordering::Relaxed),
        network_irqs: NETWORK_IRQS.load(Ordering::Relaxed),
    }
}

#[no_mangle]
extern "C" fn genos_irq0_rust(frame: *mut userspace::UserContext) -> u64 {
    arch::with_irq_context(|| {
        TICKS.fetch_add(1, Ordering::Relaxed);
        with_clock(Clock::hardware_tick);
        let preempted = userspace::timer_preempt(frame);
        unsafe { pic_eoi(0) };
        u64::from(preempted)
    })
}

#[no_mangle]
extern "C" fn genos_irq1_rust() {
    arch::with_irq_context(|| {
        KEYBOARD_IRQS.fetch_add(1, Ordering::Relaxed);
        input_hw::keyboard_irq();
        unsafe { pic_eoi(1) };
    })
}

#[no_mangle]
extern "C" fn genos_irq12_rust() {
    arch::with_irq_context(|| {
        MOUSE_IRQS.fetch_add(1, Ordering::Relaxed);
        input_hw::mouse_irq();
        unsafe { pic_eoi(12) };
    })
}

#[no_mangle]
extern "C" fn genos_irq48_rust() {
    arch::with_irq_context(|| {
        NETWORK_IRQS.fetch_add(1, Ordering::Relaxed);
        crate::network_device::record_virtio_interrupt();
        // SAFETY: this MSI-X vector is routed to the BSP local APIC; acknowledge
        // its identity-mapped EOI register without touching protocol state.
        unsafe { core::ptr::write_volatile(0xfee0_00b0 as *mut u32, 0) };
    })
}

#[no_mangle]
extern "C" fn genos_vector_rust(frame: &ExceptionFrame, sampled_cr2: u64) -> u64 {
    // Entry owns an aligned immutable frame on its TSS stack. Interrupt gates
    // clear IF. Fatal/NMI/debug stacks do not overlap the ordinary IRQ stack.
    let cr2 = if frame.vector == 14 { sampled_cr2 } else { 0 };
    if (32..48).contains(&frame.vector) {
        arch::with_irq_context(|| unexpected_pic_irq((frame.vector - 32) as u8));
        return 0;
    }
    #[cfg(feature = "performance-metrics")]
    if process_local(frame.vector, frame.cs) {
        crate::performance::enter(kernel::masked_span::Origin::Gate, None);
    }
    print_fault(frame, cr2);
    if process_local(frame.vector, frame.cs)
        && userspace::terminate_current_fault(frame.vector as u8, frame.error, frame.rip, cr2)
    {
        return 1;
    }
    crate::serial::println("EXCEPTION_FATAL_HALT");
    arch::disable_interrupts();
    arch::halt_loop();
}

fn print_fault(frame: &ExceptionFrame, cr2: u64) {
    crate::serial::print("EXCEPTION_FRAME vector=");
    crate::serial::print_u64(frame.vector);
    crate::serial::print(" cpl=");
    crate::serial::print_u64(frame.cs & 3);
    for (label, value) in [
        (" error=0x", frame.error),
        (" rip=0x", frame.rip),
        (" cs=0x", frame.cs),
        (" rflags=0x", frame.rflags),
        (" rsp=0x", frame.rsp),
        (" ss=0x", frame.ss),
        (" cr2=0x", cr2),
    ] {
        crate::serial::print(label);
        crate::serial::print_hex(value);
    }
    crate::serial::println("");
}

fn unexpected_pic_irq(irq: u8) {
    // SAFETY: only the remapped PIC range reaches this function, so irq < 16.
    // IF is clear on the BSP; command/mask accesses cannot race normal IRQ work.
    unsafe {
        let in_service = match irq {
            7 => {
                arch::outb(PIC1_COMMAND, PIC_READ_ISR);
                arch::inb(PIC1_COMMAND) & 0x80 != 0
            }
            15 => {
                arch::outb(PIC2_COMMAND, PIC_READ_ISR);
                arch::inb(PIC2_COMMAND) & 0x80 != 0
            }
            _ => true,
        };
        if in_service {
            // An unowned real IRQ is masked before EOI to prevent a storm.
            let port = if irq < 8 { PIC1_DATA } else { PIC2_DATA };
            let mask = arch::inb(port);
            arch::outb(port, mask | (1 << (irq & 7)));
        }
        let (master, slave) = pic_eoi_policy(irq, in_service);
        if slave {
            arch::outb(PIC2_COMMAND, PIC_EOI);
        }
        if master {
            arch::outb(PIC1_COMMAND, PIC_EOI);
        }
    }
}

unsafe fn remap_pic() {
    arch::outb(PIC1_COMMAND, 0x11);
    io_wait();
    arch::outb(PIC2_COMMAND, 0x11);
    io_wait();
    arch::outb(PIC1_DATA, 0x20);
    io_wait();
    arch::outb(PIC2_DATA, 0x28);
    io_wait();
    arch::outb(PIC1_DATA, 4);
    io_wait();
    arch::outb(PIC2_DATA, 2);
    io_wait();
    arch::outb(PIC1_DATA, 0x01);
    io_wait();
    arch::outb(PIC2_DATA, 0x01);
    io_wait();
    arch::outb(PIC1_DATA, 0b1111_1000);
    arch::outb(PIC2_DATA, 0b1110_1111);
}

unsafe fn init_pit_100hz() {
    let divisor: u16 = 11932;
    arch::outb(0x43, 0x36);
    arch::outb(0x40, (divisor & 0xff) as u8);
    arch::outb(0x40, (divisor >> 8) as u8);
}

unsafe fn pic_eoi(irq: u8) {
    if irq >= 8 {
        arch::outb(PIC2_COMMAND, PIC_EOI);
    }
    arch::outb(PIC1_COMMAND, PIC_EOI);
}

unsafe fn io_wait() {
    arch::outb(0x80, 0);
}
