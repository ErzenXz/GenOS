use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};
use kernel::boot_cpu::{BootClaim, Features as BootFeatures};
use kernel::execution_state::{ExecutionState, Scope};
use kernel::permanent_dma::PermanentDma;
use kernel::stack::{GuardedStack, Layout as StackLayout, GUARD_BYTES};

// Entry can leave a user's floating-point state live while Rust handles the
// trap. The pinned bare-metal soft-float target must never consume that state.
#[cfg(any(
    target_feature = "sse",
    target_feature = "sse2",
    target_feature = "avx",
    target_feature = "avx512f"
))]
compile_error!("kernel Rust must use the x86_64-unknown-none soft-float target without SIMD");

static BOOT_CLAIM: BootClaim = BootClaim::new();
// SAFETY: this immutable reference covers only the disjoint atomic flag; it
// never borrows live stack, descriptor or assembly-owned state.
static STACK_GUARDS_READY: &AtomicBool =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.stack_guards_ready) };
static EXECUTION: &ExecutionState = &crate::cpu::BSP.execution;
const IA32_APIC_BASE: u32 = 0x1b;

/// First operation at the kernel entry point, before UART, tables or memory.
/// Rejected entrants must halt without accessing BSP-owned mutable state.
/// IF remains clear on both success and rejection.
pub fn claim_boot_cpu() -> bool {
    // Firmware may leave IF set. No timestamp or BSP access before admission.
    raw_cli();
    let (features, apic_base) = boot_cpu_identity();
    BOOT_CLAIM.claim(features, apic_base) && BOOT_STACK.try_claim().is_ok()
}

fn boot_cpu_identity() -> (BootFeatures, Option<u64>) {
    use core::arch::x86_64::__cpuid;
    // CPUID exists in long mode. Do not query a missing basic feature leaf.
    if __cpuid(0).eax < 1 {
        return (BootFeatures::from_cpuid(0, 0), None);
    }
    let leaf = __cpuid(1);
    let features = BootFeatures::from_cpuid(leaf.ebx, leaf.edx);
    if !features.can_read_apic_base() {
        return (features, None);
    }
    let (low, high): (u32, u32);
    // SAFETY: CPL0 x86_64 entry with a valid firmware-provided stack and IF
    // clear. CPUID reported both MSR and local APIC support, establishing the
    // architectural IA32_APIC_BASE read contract. No shared memory or APIC
    // state is mutated. EDX:EAX are outputs and ECX selects the register;
    // RDMSR leaves flags and stack intact and returns to the caller.
    unsafe {
        asm!("rdmsr", in("ecx") IA32_APIC_BASE, out("eax") low, out("edx") high,
             options(nomem, nostack, preserves_flags));
    }
    (features, Some((u64::from(high) << 32) | u64::from(low)))
}

// Reserved by the kernel ELF's BSS segment; the frame allocator never grants
// these pages to applications. Admission happens before this shared stack is used.
const BOOT_STACK_SIZE: usize = 2 * 1024 * 1024;

/// Transfer the admitted BSP from its small firmware entry frame to kernel storage.
///
/// # Safety
/// The caller must own the irreversible boot claim, have IF clear, and pass an
/// immutable boot-lifetime BootInfo. Firmware mappings must cover the loaded ELF.
/// No second entrant may use this stack. The SysV64 arguments arrive in RDI/RSI;
/// RDI survives unchanged and CALL establishes the required 16-byte alignment.
/// This transfer never returns and creates no references to the mutable stack.
#[unsafe(naked)]
pub unsafe extern "sysv64" fn enter_boot_stack(
    _boot_info: &'static genos_abi::BootInfo,
    _entry: extern "sysv64" fn(&'static genos_abi::BootInfo) -> !,
) -> ! {
    core::arch::naked_asm!(
        // Fill before making the first kernel stack frame, preserving the two
        // SysV argument registers in scratch GPRs across REP STOSQ. The range
        // excludes both guard pages and remains reserved for this admitted BSP.
        "mov r8, rdi",
        "mov r9, rsi",
        "lea rdi, [rip + {stack}]",
        "add rdi, {stack_offset}",
        "add rdi, {guard}",
        "mov rcx, {words}",
        "mov rax, {watermark}",
        "cld",
        "rep stosq",
        "mov rsp, rdi",
        "mov rdi, r8",
        "xor ebp, ebp",
        "call r9",
        "ud2",
        stack = sym crate::cpu::BSP_ARCH,
        stack_offset = const core::mem::offset_of!(Architecture, boot_stack)
            + PermanentDma::<GuardedStack<BOOT_STACK_SIZE>>::payload_offset(),
        guard = const GUARD_BYTES,
        words = const BOOT_STACK_SIZE / 8,
        watermark = const kernel::stack::WATERMARK_WORD,
    );
}

const KERNEL_CODE_SELECTOR: u16 = 0x08;
const KERNEL_DATA_SELECTOR: u16 = 0x10;
const TSS_SELECTOR: u16 = 0x18;
const INTERRUPT_IST_INDEX: u16 = 1;
const INTERRUPT_STACK_SIZE: usize = 64 * 1024;
const PRIVILEGE_STACK_SIZE: usize = 64 * 1024;
const EMERGENCY_STACK_SIZE: usize = 16 * 1024;

#[repr(C, packed)]
struct DescriptorTablePointer {
    limit: u16,
    base: u64,
}

#[repr(C, packed)]
struct TaskStateSegment {
    reserved1: u32,
    rsp: [u64; 3],
    reserved2: u64,
    ist: [u64; 7],
    reserved3: u64,
    reserved4: u16,
    iomap_base: u16,
}

impl TaskStateSegment {
    const fn new() -> Self {
        Self {
            reserved1: 0,
            rsp: [0; 3],
            reserved2: 0,
            ist: [0; 7],
            reserved3: 0,
            reserved4: 0,
            iomap_base: core::mem::size_of::<TaskStateSegment>() as u16,
        }
    }
}

#[repr(C, align(4096))]
struct Idt([IdtEntry; 256]);

// The IDT protection call maps exactly one isolated payload page.
const _: () = assert!(core::mem::size_of::<Idt>() == 4096);

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    options: u16,
    offset_mid: u16,
    offset_high: u32,
    reserved: u32,
}

impl IdtEntry {
    const fn missing() -> Self {
        Self {
            offset_low: 0,
            selector: 0,
            options: 0,
            offset_mid: 0,
            offset_high: 0,
            reserved: 0,
        }
    }

    fn new(vector: usize, handler: unsafe extern "C" fn(), user_callable: bool) -> Self {
        let addr = handler as usize as u64;
        let ist = if user_callable {
            0
        } else {
            kernel::exception::ist_index(vector)
        };
        Self {
            offset_low: addr as u16,
            selector: KERNEL_CODE_SELECTOR,
            options: (if user_callable { 0xee00 } else { 0x8e00 }) | ist,
            offset_mid: (addr >> 16) as u16,
            offset_high: (addr >> 32) as u32,
            reserved: 0,
        }
    }
}

// The atomic BSP entry/table gates own these objects with IF clear. The IDT
// has its own page and becomes CPU-enforced read-only after IRQ installation.
#[repr(C)]
pub(crate) struct Architecture {
    // A dedicated complete page: sealing the IDT never covers mutable fields.
    idt: PermanentDma<Idt>,
    stack_guards_ready: AtomicBool,
    gdt: PermanentDma<[u64; 7]>,
    tss: PermanentDma<TaskStateSegment>,
    pub(crate) entry: kernel::cpu_entry::EntryState,
    pub(crate) user_return: kernel::cpu_entry::ReturnState,
    boot_stack: PermanentDma<GuardedStack<BOOT_STACK_SIZE>>,
    interrupt_stack: PermanentDma<GuardedStack<INTERRUPT_STACK_SIZE>>,
    privilege_stack: PermanentDma<GuardedStack<PRIVILEGE_STACK_SIZE>>,
    double_fault_stack: PermanentDma<GuardedStack<EMERGENCY_STACK_SIZE>>,
    nmi_stack: PermanentDma<GuardedStack<EMERGENCY_STACK_SIZE>>,
    machine_check_stack: PermanentDma<GuardedStack<EMERGENCY_STACK_SIZE>>,
    debug_stack: PermanentDma<GuardedStack<EMERGENCY_STACK_SIZE>>,
}

impl Architecture {
    pub(crate) const fn new() -> Self {
        Self {
            idt: PermanentDma::new(Idt([IdtEntry::missing(); 256])),
            stack_guards_ready: AtomicBool::new(false),
            gdt: PermanentDma::new([0; 7]),
            tss: PermanentDma::new(TaskStateSegment::new()),
            entry: kernel::cpu_entry::EntryState::new(),
            user_return: kernel::cpu_entry::ReturnState::new(),
            boot_stack: PermanentDma::new(GuardedStack::new()),
            interrupt_stack: PermanentDma::new(GuardedStack::new()),
            privilege_stack: PermanentDma::new(GuardedStack::new()),
            double_fault_stack: PermanentDma::new(GuardedStack::new()),
            nmi_stack: PermanentDma::new(GuardedStack::new()),
            machine_check_stack: PermanentDma::new(GuardedStack::new()),
            debug_stack: PermanentDma::new(GuardedStack::new()),
        }
    }
}

const _: () = {
    assert!(core::mem::size_of::<Idt>() == 4096);
    assert!(core::mem::offset_of!(Architecture, idt) == 0);
    assert!(core::mem::offset_of!(Architecture, gdt) >= core::mem::size_of::<PermanentDma<Idt>>());
    assert!(PermanentDma::<Idt>::payload_offset() == 4096);
    assert!(core::mem::offset_of!(Architecture, boot_stack).is_multiple_of(4096));
    assert!(core::mem::offset_of!(Architecture, interrupt_stack).is_multiple_of(4096));
    assert!(core::mem::offset_of!(Architecture, privilege_stack).is_multiple_of(4096));
    assert!(core::mem::offset_of!(Architecture, double_fault_stack).is_multiple_of(4096));
    assert!(core::mem::offset_of!(Architecture, nmi_stack).is_multiple_of(4096));
    assert!(core::mem::offset_of!(Architecture, machine_check_stack).is_multiple_of(4096));
    assert!(core::mem::offset_of!(Architecture, debug_stack).is_multiple_of(4096));
};

// PermanentDma keeps CPU-owned table and stack backing immovable, with one
// irreversible initialization claim and no Rust references to its payloads.
// SAFETY: these references cover only the disjoint claim wrappers, never the
// surrounding architecture record, hardware-owned tables or live stack bytes.
// The record is permanent; each wrapper keeps its irreversible claim contract.
static IDT: &PermanentDma<Idt> = unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.idt) };
static GDT: &PermanentDma<[u64; 7]> = unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.gdt) };
static TSS: &PermanentDma<TaskStateSegment> =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.tss) };

static BOOT_STACK: &PermanentDma<GuardedStack<BOOT_STACK_SIZE>> =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.boot_stack) };
static INTERRUPT_STACK: &PermanentDma<GuardedStack<INTERRUPT_STACK_SIZE>> =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.interrupt_stack) };
static PRIVILEGE_STACK: &PermanentDma<GuardedStack<PRIVILEGE_STACK_SIZE>> =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.privilege_stack) };
static DOUBLE_FAULT_STACK: &PermanentDma<GuardedStack<EMERGENCY_STACK_SIZE>> =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.double_fault_stack) };
static NMI_STACK: &PermanentDma<GuardedStack<EMERGENCY_STACK_SIZE>> =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.nmi_stack) };
static MACHINE_CHECK_STACK: &PermanentDma<GuardedStack<EMERGENCY_STACK_SIZE>> =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.machine_check_stack) };
static DEBUG_STACK: &PermanentDma<GuardedStack<EMERGENCY_STACK_SIZE>> =
    unsafe { &*core::ptr::addr_of!(crate::cpu::BSP_ARCH.debug_stack) };

/// These addresses describe reserved storage, without referencing its unmapped
/// guards. The ordering is also the bounded guard-proof fixture's stack index.
pub fn stack_regions() -> [(&'static str, StackLayout); 7] {
    [
        ("boot", BOOT_STACK.as_ptr() as u64, BOOT_STACK_SIZE),
        ("irq", INTERRUPT_STACK.as_ptr() as u64, INTERRUPT_STACK_SIZE),
        (
            "privilege",
            PRIVILEGE_STACK.as_ptr() as u64,
            PRIVILEGE_STACK_SIZE,
        ),
        (
            "double-fault",
            DOUBLE_FAULT_STACK.as_ptr() as u64,
            EMERGENCY_STACK_SIZE,
        ),
        ("nmi", NMI_STACK.as_ptr() as u64, EMERGENCY_STACK_SIZE),
        (
            "machine-check",
            MACHINE_CHECK_STACK.as_ptr() as u64,
            EMERGENCY_STACK_SIZE,
        ),
        ("debug", DEBUG_STACK.as_ptr() as u64, EMERGENCY_STACK_SIZE),
    ]
    .map(|(name, base, size)| {
        (
            name,
            StackLayout::new(base, size).expect("static stack geometry"),
        )
    })
}

/// Install all guards after the image's BSS was split into protected 4 KiB
/// mappings, before IRQ enable or construction of a process root.
pub fn install_stack_guards() -> Result<(), crate::paging::PagingError> {
    if interrupts_enabled() {
        return Err(crate::paging::PagingError::InvalidAddress);
    }
    let regions = stack_regions();
    let pointer: u64;
    // SAFETY: reading the current CPL0 RSP changes no flags, memory or stack.
    unsafe {
        asm!("mov {}, rsp", out(reg) pointer, options(nomem, nostack, preserves_flags));
    }
    if !regions[0].1.contains_stack_pointer(pointer)
        || regions.iter().enumerate().any(|(index, (_, region))| {
            regions[index + 1..]
                .iter()
                .any(|(_, other)| region.overlaps(*other))
        })
    {
        return Err(crate::paging::PagingError::InvalidAddress);
    }
    for (_, region) in regions {
        for guard in region.guards() {
            // SAFETY: the page-aligned static GuardedStack geometry dedicates
            // these pages to inaccessible guards, disjoint from every usable
            // stack and live object. BSP startup owns their mappings with IF
            // clear. No physical frame is released or offered for allocation.
            unsafe {
                crate::paging::guard_kernel_page(guard)?;
            }
        }
    }
    crate::serial::println("KERNEL_STACK_GUARDS_READY stacks=7 guards=14 bytes=4096");
    STACK_GUARDS_READY.store(true, Ordering::Release);
    Ok(())
}

/// Quiescent BSP measurements over usable storage only. No slice/reference is
/// created over live stack frames; assembly reads sample physical word bits.
pub fn stack_usage() -> Option<[(&'static str, usize, usize); 7]> {
    if !STACK_GUARDS_READY.load(Ordering::Acquire) {
        return None;
    }
    without_interrupts(|| {
        Some(stack_regions().map(|(name, region)| {
            let capacity = (region.top - region.usable_start) as usize;
            let used = kernel::stack::touched_bytes(capacity / 8, |index| {
                let value: u64;
                // SAFETY: this page-aligned usable range remains supervisor-
                // mapped and the index is bounded by capacity/8. The scan never
                // touches guards or creates typed reads/references to live Rust
                // locals, padding or moved values: MOV samples hardware bits
                // into a newly defined register output. IF is clear on the sole
                // BSP; NMI/fatal paths do not return and mutate this sample.
                unsafe {
                    asm!(
                        "mov {value}, qword ptr [{address}]",
                        address = in(reg) region.usable_start + index as u64 * 8,
                        value = out(reg) value,
                        options(nostack, readonly, preserves_flags),
                    );
                }
                value
            })
            .expect("bounded stack capacity");
            (name, capacity, used)
        }))
    })
}

/// Retain measurements and enforce a one-page observed margin in qualification
/// runs. Guard/probe policy supplies containment independently of this estimate.
pub fn report_stack_usage() -> bool {
    let Some(usage) = stack_usage() else {
        return false;
    };
    let mut margin = true;
    for (name, capacity, used) in usage {
        let remaining = capacity - used;
        crate::serial::print("KERNEL_STACK_USAGE name=");
        crate::serial::print(name);
        for (label, value) in [
            (" capacity=", capacity),
            (" touched=", used),
            (" remaining=", remaining),
        ] {
            crate::serial::print(label);
            crate::serial::print_u64(value as u64);
        }
        crate::serial::println("");
        margin &= remaining >= kernel::stack::MIN_REMAINING_BYTES;
    }
    margin
}

pub fn init() {
    disable_interrupts();
    let (features, apic_base) = boot_cpu_identity();
    if !BOOT_CLAIM.begin_table_init(features, apic_base) {
        halt_loop();
    }
    if !init_xstate() {
        crate::serial::println("CPU_XSTATE_UNSUPPORTED required=x87,mmx,fxsr,sse,sse2");
        halt_loop();
    }
    crate::serial::print("SMP_DISABLED policy=bsp-only active_cpus=1 initial_apic_id=");
    crate::serial::print_u64(u64::from(features.initial_apic_id));
    crate::serial::print(" cpuid_max_logical_per_package=");
    crate::serial::print_u64(u64::from(features.max_logical_per_package));
    crate::serial::println("");
    // SAFETY: the hardware BSP role and irreversible atomic table-init claim
    // above admit exactly one entrant. IF is clear. All table entries and
    // stack addresses are initialized before LIDT publishes the new table.
    unsafe {
        init_gdt();
        init_idt();
    }
    crate::serial::println("IDT initialized");
    if !init_auxiliary_state() {
        crate::serial::println("CPU_AUX_STATE_FAILED");
        halt_loop();
    }
    init_machine_check();
    crate::serial::println("EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5");
    if !BOOT_CLAIM.finish_table_init(features, apic_base) {
        halt_loop();
    }
}

pub fn begin_interrupt_init() -> bool {
    let (features, apic_base) = boot_cpu_identity();
    BOOT_CLAIM.begin_interrupt_init(features, apic_base)
}

pub fn finish_interrupt_init() -> bool {
    let (features, apic_base) = boot_cpu_identity();
    BOOT_CLAIM.finish_interrupt_init(features, apic_base)
}

pub fn interrupts_ready() -> bool {
    let (features, apic_base) = boot_cpu_identity();
    BOOT_CLAIM.interrupts_ready(features, apic_base)
}

fn init_machine_check() {
    let features = core::arch::x86_64::__cpuid(1).edx;
    let available = features & ((1 << 7) | (1 << 14)) == (1 << 7) | (1 << 14);
    let mut cr4: u64;
    // SAFETY: BSP startup owns CR4, IF is clear and the normalized IDT plus
    // assembly terminal stack policy are installed. CPUID gates architectural
    // MCE/MCA support. The handler always halts and never claims recovery from
    // machine state corruption; unsupported CPUs leave MCE disabled.
    unsafe {
        asm!("mov {}, cr4", out(reg) cr4, options(nostack, preserves_flags));
        cr4 = if available {
            cr4 | (1 << 6)
        } else {
            cr4 & !(1 << 6)
        };
        asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
        asm!("mov {}, cr4", out(reg) cr4, options(nostack, preserves_flags));
    }
    if (cr4 & (1 << 6) != 0) != available {
        crate::serial::println("CPU_MACHINE_CHECK_FAILED");
        halt_loop();
    }
    crate::serial::println(if available {
        "CPU_MACHINE_CHECK_READY available=1 policy=halt"
    } else {
        "CPU_MACHINE_CHECK_READY available=0 policy=unsupported"
    });
}

fn init_auxiliary_state() -> bool {
    // SAFETY: the admitted BSP owns initialization, IF is clear and the kernel
    // GDT/IDT are installed. No user process exists. Null LDTR prevents access
    // to inherited firmware LDT descriptors; flat GDT entries have zero bases.
    // FSGSBASE is disabled by init_xstate and users cannot write MSRs/MOV DR.
    // These fixed, architectural MSRs/registers exist in long mode. Unexpected
    // faults deliberately halt through the installed kernel exception policy.
    unsafe {
        asm!(
            "mov dr7, {off}", "mov dr0, {zero}", "mov dr1, {zero}",
            "mov dr2, {zero}", "mov dr3, {zero}", "mov dr6, {status}",
            off = in(reg) 0x400u64, zero = in(reg) 0u64,
            status = in(reg) 0xffff_0ff0u64, options(nostack, preserves_flags),
        );
        for msr in [0xc000_0100u32, 0xc000_0101, 0xc000_0102] {
            asm!("wrmsr", in("ecx") msr, in("eax") 0u32, in("edx") 0u32,
                options(nostack, preserves_flags));
        }
        // INT 0x80 is the only kernel entry ABI. SEP-capable CPUs must not
        // retain firmware's SYSENTER selectors, entry point or stack.
        if core::arch::x86_64::__cpuid(1).edx & (1 << 11) != 0 {
            for msr in [0x174u32, 0x175, 0x176] {
                asm!("wrmsr", in("ecx") msr, in("eax") 0u32, in("edx") 0u32,
                    options(nostack, preserves_flags));
                let (low, high): (u32, u32);
                asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high,
                    options(nostack, preserves_flags));
                if low != 0 || high != 0 {
                    return false;
                }
            }
        }
        for msr in [0xc000_0100u32, 0xc000_0101, 0xc000_0102] {
            let (low, high): (u32, u32);
            asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high,
                options(nostack, preserves_flags));
            if low != 0 || high != 0 {
                return false;
            }
        }
        let (dr0, dr1, dr2, dr3, dr6, dr7): (u64, u64, u64, u64, u64, u64);
        asm!("mov {}, dr0", out(reg) dr0, options(nostack, preserves_flags));
        asm!("mov {}, dr1", out(reg) dr1, options(nostack, preserves_flags));
        asm!("mov {}, dr2", out(reg) dr2, options(nostack, preserves_flags));
        asm!("mov {}, dr3", out(reg) dr3, options(nostack, preserves_flags));
        asm!("mov {}, dr6", out(reg) dr6, options(nostack, preserves_flags));
        asm!("mov {}, dr7", out(reg) dr7, options(nostack, preserves_flags));
        let ldt: u16;
        asm!("sldt {0:x}", out(reg) ldt, options(nostack, preserves_flags));
        if dr0 | dr1 | dr2 | dr3 != 0 || dr7 != 0x400 || dr6 & 0xe00f != 0 || ldt != 0 {
            return false;
        }
    }
    crate::serial::println(
        "CPU_AUX_STATE_READY selectors=private fsbase=0 gsbase=0 kernelgsbase=0 debug=off ldt=off",
    );
    crate::serial::println("CPU_FAST_ENTRY_DISABLED syscall=off sysenter=off");
    true
}

fn init_xstate() -> bool {
    use core::arch::x86_64::__cpuid;
    use kernel::xstate;
    if __cpuid(0).eax < 1 || !xstate::supported(__cpuid(1).edx) {
        return false;
    }
    let (mut cr0, mut cr4): (u64, u64);
    let (mut low, high): (u32, u32);
    // SAFETY: the admitted BSP owns initialization with IF clear and no user
    // state yet. CPUID above establishes FXSAVE/SSE availability. CR0 disables
    // lazy #NM switching; CR4 enables SSE but forbids XSAVE-only components
    // and user PKRU/FS/GS base changes (PKE/FSGSBASE enable these independently
    // of OSXSAVE). General TLS and protection-key interfaces are not exposed.
    // Clear AMD's optional fast-FXSAVE bit, which can omit XMM at CPL0, and
    // SCE: firmware's unowned SYSCALL entry must not be available to Ring 3. EFER
    // exists in long mode, and all other bits remain unchanged. These writes
    // alter no memory mappings or stack state; readback gates publication.
    unsafe {
        asm!("mov {}, cr0", out(reg) cr0, options(nostack));
        asm!("mov {}, cr4", out(reg) cr4, options(nostack));
        cr0 = (cr0 | xstate::CR0_REQUIRED) & !xstate::CR0_FORBIDDEN;
        cr4 = (cr4 | xstate::CR4_REQUIRED)
            & !(xstate::CR4_OSXSAVE | xstate::CR4_PKE | xstate::CR4_FSGSBASE);
        asm!("mov cr0, {}", in(reg) cr0, options(nostack));
        asm!("mov cr4, {}", in(reg) cr4, options(nostack));
        asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") low, out("edx") high, options(nostack));
        low &= !((xstate::EFER_FFXSR | xstate::EFER_SCE) as u32);
        asm!("wrmsr", in("ecx") 0xc000_0080u32, in("eax") low, in("edx") high, options(nostack));
        asm!("mov {}, cr0", out(reg) cr0, options(nostack));
        asm!("mov {}, cr4", out(reg) cr4, options(nostack));
    }
    let (low, high): (u32, u32);
    // SAFETY: same single-BSP EFER contract; this read verifies the write.
    unsafe {
        asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") low, out("edx") high, options(nostack));
    }
    if !xstate::configured(cr0, cr4, (u64::from(high) << 32) | u64::from(low)) {
        return false;
    }
    crate::serial::println(
        "CPU_XSTATE_READY mode=fxsave64 bytes=512 user=x87,mmx,sse,sse2 kernel=soft-float",
    );
    true
}

/// Called only after the supervisor-only page-table clone is active: enabling
/// SMEP on the firmware's inherited user mappings could fault kernel code.
pub fn init_page_protections() -> bool {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    use kernel::protection::{Features, CR0_WP, EFER_NXE};
    // CPUID is available on x86_64; unknown leaves are never queried.
    let features = {
        let extended = if __cpuid(0x8000_0000).eax >= 0x8000_0001 {
            __cpuid(0x8000_0001).edx
        } else {
            0
        };
        let structured = if __cpuid(0).eax >= 7 {
            __cpuid_count(7, 0).ebx
        } else {
            0
        };
        Features::from_cpuid(extended, structured)
    };
    if !features.nx {
        crate::serial::println("CPU_PROTECTIONS_UNSUPPORTED required=nx");
        return false;
    }
    let (mut low, high): (u32, u32);
    let (mut cr0, mut cr4): (u64, u64);
    // SAFETY: single BSP bootstrap, IF clear, supervisor page tables active.
    // Preserve unrelated control bits, enable only CPUID-supported features,
    // and verify the hardware state before publishing readiness.
    unsafe {
        asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") low, out("edx") high, options(nostack));
        low |= EFER_NXE as u32;
        asm!("wrmsr", in("ecx") 0xc000_0080u32, in("eax") low, in("edx") high, options(nostack));
        asm!("mov {}, cr0", out(reg) cr0, options(nostack));
        asm!("mov {}, cr4", out(reg) cr4, options(nostack));
        cr0 |= CR0_WP;
        cr4 |= features.cr4_bits();
        asm!("pushfq", "and qword ptr [rsp], -262145", "popfq");
        asm!("mov cr0, {}", in(reg) cr0, options(nostack));
        asm!("mov cr4, {}", in(reg) cr4, options(nostack));
        asm!("mov {}, cr0", out(reg) cr0, options(nostack));
        asm!("mov {}, cr4", out(reg) cr4, options(nostack));
    }
    let (efer_low, efer_high): (u32, u32);
    // SAFETY: EFER is present on every supported x86_64 CPU.
    unsafe {
        asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") efer_low, out("edx") efer_high, options(nostack));
    }
    if !features.verified((u64::from(efer_high) << 32) | u64::from(efer_low), cr0, cr4) {
        return false;
    }
    crate::serial::print("CPU_PROTECTIONS_READY nx=1 wp=1 smep=");
    crate::serial::print_u64(u64::from(features.smep));
    crate::serial::print(" smap=");
    crate::serial::print_u64(u64::from(features.smap));
    crate::serial::println("");
    true
}

/// Validation snapshot after coordinator retirement; never borrow assembly state.
#[cfg(feature = "validation-boot")]
#[allow(dead_code)] // Called by archived scheduling fixtures.
pub(crate) fn entry_retired() -> bool {
    if interrupts_enabled() {
        return false;
    }
    // SAFETY: sole admitted BSP, IF clear, called only from the coordinator
    // after returning from entry assembly. Emergency entries terminate. These
    // raw scalar reads create no borrow spanning hardware-owned record fields.
    unsafe {
        let state = core::ptr::addr_of!(crate::cpu::BSP_ARCH.user_return).read_volatile();
        let active = core::ptr::addr_of!(crate::cpu::BSP_ARCH.entry.active).read_volatile();
        active == 0 && state.retired()
    }
}

pub fn idt_address() -> u64 {
    IDT.as_ptr() as u64
}

/// Publish the isolated IDT payload page exactly once, before IRQ enable.
///
/// # Safety
/// The admitted BSP owns table initialization, with IF clear. Every vector
/// handler is installed before LIDT; later protection maps only the payload page
/// read-only. The claim flag remains outside that page. No reference covers IDT.
unsafe fn init_idt() {
    if interrupts_enabled() {
        crate::serial::println("ARCH_TABLE_STORAGE_REJECTED reason=irq policy=halt");
        halt_loop();
    }
    let mut claim = IDT.try_claim().unwrap_or_else(|_| {
        crate::serial::println("ARCH_TABLE_STORAGE_REJECTED reason=idt policy=halt");
        halt_loop();
    });
    let idt = claim.as_mut_ptr();
    // SAFETY: unique irreversible claim precedes CPU publication. All 256
    // initialized entries fit the page; no mutable or shared Rust borrow forms.
    let entries = core::ptr::addr_of_mut!((*idt).0).cast::<IdtEntry>();
    for index in 0..256 {
        entries.add(index).write(IdtEntry::new(
            index,
            crate::interrupts::vector_handler(index),
            index == crate::userspace::SYSCALL_VECTOR,
        ));
    }
    let ptr = DescriptorTablePointer {
        limit: (core::mem::size_of::<Idt>() - 1) as u16,
        base: idt as u64,
    };
    asm!("lidt [{}]", in(reg) &ptr, options(readonly, nostack, preserves_flags));
}

/// Consume auxiliary-stack initialization authority before clearing any bytes.
/// Claims never release, including partial failure: live CPU stacks cannot be
/// retired or initialized again in this boot. The boot stack is already live
/// under its separate entry claim and is never cleared here.
fn claim_auxiliary_stacks() {
    fn claim<const N: usize>(stack: &'static PermanentDma<GuardedStack<N>>) {
        if stack.try_claim().is_err() {
            crate::serial::println("ARCH_TABLE_STORAGE_REJECTED reason=stack policy=halt");
            halt_loop();
        }
    }
    if interrupts_enabled() {
        crate::serial::println("ARCH_TABLE_STORAGE_REJECTED reason=irq policy=halt");
        halt_loop();
    }
    claim(INTERRUPT_STACK);
    claim(PRIVILEGE_STACK);
    claim(DOUBLE_FAULT_STACK);
    claim(NMI_STACK);
    claim(MACHINE_CHECK_STACK);
    claim(DEBUG_STACK);
}

/// Initialize CPU-visible backing under arch::init's irreversible table claim.
///
/// # Safety
/// The caller is the admitted BSP with IF clear, before publishing this GDT/TSS
/// or invoking entry assembly. Firmware mappings cover the static allocations.
/// Later CPU descriptor writes and assembly IST writes require their permanent
/// raw backing; no Rust reference may cover either object after publication.
unsafe fn init_gdt() {
    if interrupts_enabled() {
        crate::serial::println("ARCH_TABLE_STORAGE_REJECTED reason=irq policy=halt");
        halt_loop();
    }
    let mut gdt_claim = GDT.try_claim().unwrap_or_else(|_| {
        crate::serial::println("ARCH_TABLE_STORAGE_REJECTED reason=gdt policy=halt");
        halt_loop();
    });
    let mut tss_claim = TSS.try_claim().unwrap_or_else(|_| {
        crate::serial::println("ARCH_TABLE_STORAGE_REJECTED reason=tss policy=halt");
        halt_loop();
    });
    let gdt = gdt_claim.as_mut_ptr();
    let tss = tss_claim.as_mut_ptr();
    claim_auxiliary_stacks();
    let regions = stack_regions();
    for (_, region) in &regions[1..] {
        // SAFETY: these six stacks are disjoint and have never been published
        // in our TSS. IF is clear; the current boot stack was filled by naked
        // entry and is deliberately excluded from this initialization loop.
        core::ptr::write_bytes(
            region.usable_start as *mut u8,
            0xa5,
            (region.top - region.usable_start) as usize,
        );
    }
    // SAFETY: these claims uniquely admit CPU initialization before hardware
    // publication. Packed fields may be unaligned; form raw field pointers and
    // use unaligned writes, never references. All indices are within the TSS.
    // Stack backing remains permanently reserved with disjoint aligned tops.
    let ist = core::ptr::addr_of_mut!((*tss).ist).cast::<u64>();
    ist.add((INTERRUPT_IST_INDEX - 1) as usize)
        .write_unaligned(regions[1].1.top);
    for (index, region) in regions[3..].iter().enumerate() {
        ist.add(index + 1).write_unaligned(region.1.top);
    }
    core::ptr::addr_of_mut!((*tss).rsp)
        .cast::<u64>()
        .write_unaligned(regions[2].1.top);
    // SAFETY: this boot-only publication precedes LIDT and all entry calls.
    // Raw packed-field addresses avoid unaligned Rust references. Static TSS
    // and disjoint stack storage remain supervisor-mapped for the kernel's
    // lifetime; only the admitted BSP's assembly guard writes these slots later.
    core::ptr::addr_of_mut!(crate::cpu::BSP_ARCH.entry.config).write(
        kernel::exception::EntryConfig {
            slots: core::array::from_fn(|index| ist.add(index) as u64),
            tops: [
                regions[1].1.top,
                regions[3].1.top,
                regions[4].1.top,
                regions[5].1.top,
                regions[6].1.top,
            ],
            terminal_top: regions[3].1.top,
        },
    );

    let (tss_low, tss_high) = tss_descriptor(tss as u64);
    // SAFETY: the only CPU claim initializes the complete aligned array before
    // LGDT/LTR. The CPU may later update accessed/busy bits; Rust never borrows
    // this array and never accesses it again after publication.
    gdt.write([
        0,
        0x00af_9a00_0000_ffff,
        0x00cf_9200_0000_ffff,
        tss_low,
        tss_high,
        0x00cf_f200_0000_ffff,
        0x00af_fa00_0000_ffff,
    ]);

    let ptr = DescriptorTablePointer {
        limit: (core::mem::size_of::<[u64; 7]>() - 1) as u16,
        base: gdt as u64,
    };

    asm!(
        "lgdt [{gdt_ptr}]",
        "mov ax, {data}",
        "mov ds, ax",
        "mov es, ax",
        "mov ss, ax",
        "mov ax, 0",
        "mov fs, ax",
        "mov gs, ax",
        "lldt ax",
        "push {code}",
        "lea rax, [rip + 2f]",
        "push rax",
        "retfq",
        "2:",
        "mov ax, {tss}",
        "ltr ax",
        gdt_ptr = in(reg) &ptr,
        code = const KERNEL_CODE_SELECTOR,
        data = const KERNEL_DATA_SELECTOR,
        tss = const TSS_SELECTOR,
        out("rax") _,
    );
    crate::serial::println("GDT/TSS initialized");
}

fn tss_descriptor(base: u64) -> (u64, u64) {
    let limit = (core::mem::size_of::<TaskStateSegment>() - 1) as u64;
    let low = (limit & 0xffff)
        | ((base & 0x00ff_ffff) << 16)
        | (0x89u64 << 40)
        | (((limit >> 16) & 0x0f) << 48)
        | (((base >> 24) & 0xff) << 56);
    let high = base >> 32;
    (low, high)
}

pub fn enable_interrupts() {
    #[cfg(feature = "performance-metrics")]
    crate::performance::leave(false);
    // SAFETY: CPL0 only; callers must install valid interrupt state first.
    // STI changes IF and preserves the stack. The implicit memory clobber
    // prevents protected memory operations moving past this boundary.
    unsafe { asm!("sti", options(nostack)) };
}

#[inline(always)]
fn raw_cli() {
    // SAFETY: CPL0 only. CLI clears IF without changing the stack. The
    // implicit memory clobber prevents memory accesses escaping a critical
    // section. This masks local IRQs, not NMIs, exceptions or other CPUs.
    unsafe { asm!("cli", options(nostack)) };
}

pub fn disable_interrupts() {
    #[cfg(feature = "performance-metrics")]
    let before = interrupts_enabled().then(timestamp_cycles);
    raw_cli();
    #[cfg(feature = "performance-metrics")]
    if let Some(start) = before {
        crate::performance::enter(kernel::masked_span::Origin::Cli, Some(start));
    }
}

/// Execute a bounded operation with local IRQs masked, restoring the caller's
/// IF state on every normal return. Nested sections never enable IRQs early.
/// Callers must not block or access this protected state from NMI/fatal handlers.
/// This is single-BSP serialization, not an SMP lock.
pub fn without_interrupts<R>(operation: impl FnOnce() -> R) -> R {
    struct Restore {
        enabled: bool,
        #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
        start: u64,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            if self.enabled {
                #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
                {
                    // One outer scope per enabled->masked transition. Nested
                    // scopes and IRQ callbacks do not double-count the interval.
                    let elapsed = timestamp_cycles().wrapping_sub(self.start);
                    if !crate::cpu::BSP.interrupts.masked_work.observe(elapsed) {
                        reject_latency("masked");
                    }
                }
                enable_interrupts();
            }
        }
    }
    let enabled = interrupts_enabled();
    disable_interrupts();
    let _restore = Restore {
        enabled,
        #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
        start: if enabled { timestamp_cycles() } else { 0 },
    };
    operation()
}

/// Check scope order before the subsystem creates a state borrow. The tracker
/// preserves IF and never waits. This is one BSP's execution record, not a lock
/// granting another CPU permission to run. Emergency assembly never calls it.
pub fn with_execution_scope<R>(scope: Scope, operation: impl FnOnce() -> R) -> R {
    EXECUTION
        .try_with(scope, !interrupts_enabled(), operation)
        .unwrap_or_else(|_| {
            disable_interrupts();
            crate::serial::println(match scope {
                Scope::Process => "CPU_LOCAL_ACCESS_REJECTED policy=halt",
                Scope::Network => "NETWORK_ACCESS_REJECTED policy=halt",
                Scope::Storage => "STORAGE_ACCESS_REJECTED policy=halt",
                Scope::Memory => "MEMORY_ACCESS_REJECTED policy=halt",
                Scope::Input => "INPUT_ACCESS_REJECTED policy=halt",
                Scope::Clock => "TICK_CLOCK_ACCESS_REJECTED policy=halt",
            });
            halt_loop();
        })
}

pub fn with_irq_context<R>(operation: impl FnOnce() -> R) -> R {
    #[cfg(feature = "performance-metrics")]
    crate::performance::enter(kernel::masked_span::Origin::Gate, None);
    #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
    let start = timestamp_cycles();
    let result = EXECUTION
        .try_irq(!interrupts_enabled(), operation)
        .unwrap_or_else(|_| reject_execution());
    #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
    {
        let elapsed = timestamp_cycles().wrapping_sub(start);
        if !crate::cpu::BSP.interrupts.irq_work.observe(elapsed) {
            reject_latency("irq");
        }
    }
    result
}

/// Sample returning Rust syscall dispatch, including process scope retirement.
/// Entry/xstate assembly, IRET, deferred work and process teardown are excluded.
/// The interrupt gate and entry guard own exclusion; this grants no state borrow.
pub fn with_syscall_sample<R>(operation: impl FnOnce() -> R) -> R {
    #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
    let start = {
        if interrupts_enabled() || in_irq_context() {
            reject_execution();
        }
        timestamp_cycles()
    };
    let result = operation();
    #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
    {
        let elapsed = timestamp_cycles().wrapping_sub(start);
        if interrupts_enabled() || in_irq_context() {
            reject_execution();
        }
        if !crate::cpu::BSP.interrupts.syscall_work.observe(elapsed) {
            reject_latency("syscall");
        }
    }
    result
}

/// Start a syscall sampling campaign outside IRQ/syscall dispatch with IF clear.
/// Zero observes only. Reset preserves the limit and is explicit at the caller.
#[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
#[allow(dead_code)]
pub fn configure_syscall_budget(limit: u64) {
    if interrupts_enabled() || in_irq_context() {
        reject_execution();
    }
    crate::cpu::BSP.interrupts.syscall_work.configure(limit);
}

#[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
#[allow(dead_code)]
pub fn syscall_latency(reset: bool) -> kernel::latency_budget::Snapshot {
    if interrupts_enabled() || in_irq_context() {
        reject_execution();
    }
    let state = &crate::cpu::BSP.interrupts.syscall_work;
    if reset {
        state.reset();
    }
    state.snapshot()
}

/// Observation for validation instrumentation, not permission to borrow state.
#[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
pub fn in_irq_context() -> bool {
    EXECUTION.in_irq()
}

/// Sample returning Rust IRQ callbacks, including scope admission/retirement and
/// device EOI. Assembly entry, xstate and IRET/trampoline tails are excluded.
/// Read/reset only with IF clear, outside an IRQ callback.
#[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
#[allow(dead_code)]
pub fn irq_latency(reset: bool) -> (u64, u64) {
    if interrupts_enabled() || in_irq_context() {
        reject_execution();
    }
    let state = &crate::cpu::BSP.interrupts.irq_work;
    if reset {
        state.reset();
    }
    let sample = state.snapshot();
    (sample.samples, sample.maximum)
}

fn reject_execution() -> ! {
    disable_interrupts();
    crate::serial::println("EXECUTION_CONTEXT_REJECTED policy=halt");
    halt_loop();
}

/// Diagnostic observation only. Call with IF clear, outside a measured scope.
/// The sample covers post-CLI timestamp to callback retirement, excluding the
/// recorder tail before STI. Raw CLI/entry/IRET spans are not measured here.
#[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
#[allow(dead_code)]
pub fn masked_latency(reset: bool) -> (u64, u64) {
    if interrupts_enabled() {
        reject_execution();
    }
    let state = &crate::cpu::BSP.interrupts.masked_work;
    if reset {
        state.reset();
    }
    let sample = state.snapshot();
    (sample.samples, sample.maximum)
}

/// Configure sampled callback budgets for one validation campaign. Zero keeps
/// observation only. This does not cover assembly tails or pending-edge delay.
#[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
#[allow(dead_code)]
pub fn configure_latency_budgets(masked: u64, irq: u64) {
    if interrupts_enabled() || in_irq_context() {
        reject_execution();
    }
    crate::cpu::BSP.interrupts.masked_work.configure(masked);
    crate::cpu::BSP.interrupts.irq_work.configure(irq);
}

#[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
fn reject_latency(kind: &str) -> ! {
    disable_interrupts();
    crate::serial::print("LATENCY_BUDGET_REJECTED kind=");
    crate::serial::print(kind);
    crate::serial::println(" policy=halt");
    halt_loop();
}

pub fn interrupts_enabled() -> bool {
    let flags: u64;
    unsafe {
        asm!(
            "pushfq",
            "pop {}",
            out(reg) flags,
            options(preserves_flags),
        )
    };
    flags & (1 << 9) != 0
}

pub fn timestamp_cycles() -> u64 {
    let low: u32;
    let high: u32;
    unsafe {
        asm!(
            "lfence",
            "rdtsc",
            out("eax") low,
            out("edx") high,
            options(nomem, nostack, preserves_flags),
        );
    }
    (u64::from(high) << 32) | u64::from(low)
}

pub fn halt_loop() -> ! {
    loop {
        unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) };
    }
}

#[allow(dead_code)]
// Retained for the legacy recovery console until ROADMAP F4 isolates that path.
pub fn reboot() -> ! {
    unsafe {
        loop {
            if inb(0x64) & 0x02 == 0 {
                outb(0x64, 0xfe);
            }
        }
    }
}

#[allow(dead_code)]
// Retained for the legacy recovery console until ROADMAP F4 isolates that path.
pub fn shutdown() -> ! {
    unsafe {
        outw(0x604, 0x2000);
        outw(0xb004, 0x2000);
    }
    halt_loop();
}

pub unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags));
    value
}

pub unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    asm!("in ax, dx", out("ax") value, in("dx") port, options(nomem, nostack, preserves_flags));
    value
}

pub unsafe fn inl(port: u16) -> u32 {
    let value: u32;
    asm!("in eax, dx", out("eax") value, in("dx") port, options(nomem, nostack, preserves_flags));
    value
}

pub unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

pub unsafe fn outw(port: u16, value: u16) {
    asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags));
}

pub unsafe fn outl(port: u16, value: u32) {
    asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags));
}
