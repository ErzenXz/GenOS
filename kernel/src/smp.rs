//! Terminal, opt-in xAPIC startup experiment. APs never enter BSP runtime code.
use core::{
    arch::asm,
    ptr,
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use genos_abi::{BootInfo, MemoryRegionKind};
use kernel::{
    permanent_dma::PermanentDma,
    smp_topology::{parse_madt, StartupPhase, StartupState, MAX_CPUS},
    stack::{GuardedStack, Layout},
};

core::arch::global_asm!(include_str!("smp_entry.S"));
const LOW: u64 = 0x8000;
const STACK: usize = 16 * 1024;
const NX: u64 = 1 << 63;
const POLLS: usize = 20_000_000;
// Immutable-archive fault fixture changes only this constant, never the protocol.
const SUPPRESS_REPORT: bool = false;

#[repr(C, packed)]
struct TablePointer {
    limit: u16,
    base: u64,
}
#[repr(C, packed)]
struct Tss {
    reserved: u32,
    rsp: [u64; 3],
    reserved2: u64,
    ist: [u64; 7],
    reserved3: u64,
    reserved4: u16,
    iomap: u16,
}
impl Tss {
    const fn new() -> Self {
        Self {
            reserved: 0,
            rsp: [0; 3],
            reserved2: 0,
            ist: [0; 7],
            reserved3: 0,
            reserved4: 0,
            iomap: 104,
        }
    }
}
#[repr(C, align(4096))]
struct ApArchitecture {
    stack: GuardedStack<STACK>,
    emergency: GuardedStack<STACK>,
    gdt: [u64; 5],
    tss: Tss,
    idt: [u128; 256],
}
impl ApArchitecture {
    const fn new() -> Self {
        Self {
            stack: GuardedStack::new(),
            emergency: GuardedStack::new(),
            gdt: [0; 5],
            tss: Tss::new(),
            idt: [0; 256],
        }
    }
}
struct Ap {
    architecture: PermanentDma<ApArchitecture>,
    id: AtomicU32,
    state: StartupState,
    park_request: AtomicBool,
    stack: AtomicU64,
    root: AtomicU64,
    gdt: AtomicU64,
    tss: AtomicU64,
    flags: AtomicU64,
}
impl Ap {
    const fn new() -> Self {
        Self {
            architecture: PermanentDma::new(ApArchitecture::new()),
            id: AtomicU32::new(u32::MAX),
            state: StartupState::new(),
            park_request: AtomicBool::new(false),
            stack: AtomicU64::new(0),
            root: AtomicU64::new(0),
            gdt: AtomicU64::new(0),
            tss: AtomicU64::new(0),
            flags: AtomicU64::new(0),
        }
    }
}
static APS: [Ap; MAX_CPUS] = [const { Ap::new() }; MAX_CPUS];
#[repr(C, align(4096))]
struct Page([u64; 512]);
#[repr(C)]
struct Tables {
    root: Page,
    pdpt: Page,
    directory: Page,
    leaves: [Page; 32],
}
static TABLES: PermanentDma<Tables> = PermanentDma::new(Tables {
    root: Page([0; 512]),
    pdpt: Page([0; 512]),
    directory: Page([0; 512]),
    leaves: [const { Page([0; 512]) }; 32],
});

fn reject(reason: &str) -> ! {
    crate::serial::print("SMP_PARK_REJECTED reason=");
    crate::serial::print(reason);
    crate::serial::println(" resources=retained scheduling=disabled");
    crate::arch::halt_loop()
}

fn retained(info: &BootInfo, address: u64, length: u64) -> bool {
    address != 0
        && address.checked_add(length).is_some_and(|end| {
            info.memory_map.regions[..info.memory_map.region_count as usize]
                .iter()
                .any(|r| {
                    r.kind == MemoryRegionKind::Bootloader
                        && address >= r.start
                        && r.start
                            .checked_add(r.size)
                            .is_some_and(|limit| end <= limit)
                })
        })
}

/// Called only after BSP admission, BootInfo validation and BSP architecture init.
/// The success and failure paths are terminal; ordinary runtime never follows.
pub fn run(info: &BootInfo) {
    if crate::arch::interrupts_enabled() {
        reject("interrupts");
    }
    let mut fields = info.cmdline[..info.cmdline_len as usize]
        .split(|b| *b == b' ')
        .filter_map(|s| s.strip_prefix(b"smp_madt="));
    let address = fields
        .next()
        .and_then(|s| core::str::from_utf8(s).ok())
        .and_then(|s| u64::from_str_radix(s, 16).ok())
        .unwrap_or(0);
    if fields.next().is_some()
        || address & 4095 != 0
        || !retained(info, address, 4096)
        || !retained(info, LOW, 4096)
    {
        reject("handoff");
    }
    // SAFETY: the loader handed off this initialized, private, immutable MADT
    // page. BootInfo validation and retained() bound the mapped loader extent;
    // neither allocator nor AP writes it. No reference survives this probe.
    let madt = unsafe { core::slice::from_raw_parts(address as *const u8, 4096) };
    let bsp = core::arch::x86_64::__cpuid(1).ebx >> 24;
    let topology = parse_madt(madt, bsp).unwrap_or_else(|_| reject("madt"));
    let base = read_msr(0x1b);
    if base & (1 << 10) != 0
        || base & (1 << 11) == 0
        || base & 0x000f_ffff_ffff_f000 != topology.local_apic_address
        || core::arch::x86_64::__cpuid(0x8000_0000).eax < 0x8000_0001
        || core::arch::x86_64::__cpuid(0x8000_0001).edx & (1 << 20) == 0
    {
        reject("xapic-or-nx");
    }
    let root = prepare_tables();
    unsafe extern "C" {
        static smp_trampoline_start: u8;
        static smp_trampoline_end: u8;
    }
    let source = ptr::addr_of!(smp_trampoline_start);
    let length = ptr::addr_of!(smp_trampoline_end) as usize - source as usize;
    if length > 0xf00 {
        reject("trampoline-size");
    }
    // SAFETY: BSP owns the loader-reserved low page, before any INIT. The
    // source is immutable linked assembly; copy ends before mailbox storage.
    // All mailbox writes precede IPI publication and are never changed later.
    unsafe {
        ptr::copy_nonoverlapping(source, LOW as *mut u8, length);
        ((LOW + 0xf00) as *mut u32).write(root as u32);
        ((LOW + 0xf08) as *mut u64).write(ap_entry as *const () as u64);
        for (index, ap) in APS.iter().enumerate() {
            ((LOW + 0xf20 + index as u64 * 16) as *mut u32).write(u32::MAX);
            ((LOW + 0xf28 + index as u64 * 16) as *mut u64).write(0);
            ap.id.store(u32::MAX, Ordering::Relaxed);
        }
        for (index, id) in topology
            .apic_ids()
            .iter()
            .copied()
            .filter(|id| *id != bsp)
            .enumerate()
        {
            let ap = &APS[index];
            let storage = ap.architecture.as_ptr();
            let stack = Layout::new(ptr::addr_of!((*storage).stack) as u64, STACK).unwrap();
            ap.id.store(id, Ordering::Release);
            ((LOW + 0xf20 + index as u64 * 16) as *mut u32).write(id);
            ((LOW + 0xf28 + index as u64 * 16) as *mut u64).write(stack.top);
        }
    }
    crate::serial::print("SMP_DISCOVERED cpus=");
    crate::serial::print_u64(topology.cpu_count() as u64);
    crate::serial::println(" policy=park-only");
    // The MMIO mapping/cache policy is the named QEMU/OVMF xAPIC profile. No
    // physical-device claim is made. Mask all BSP LAPIC LVT inputs; PIC/IF stay off.
    let lapic = topology.local_apic_address;
    if mmio_read(lapic, 0x20) >> 24 != bsp {
        reject("apic-identity");
    }
    for offset in [0x320, 0x330, 0x340, 0x350, 0x360, 0x370] {
        mmio_write(lapic, offset, 1 << 16);
    }
    mmio_write(lapic, 0xf0, 0x1ff);
    for (index, ap) in APS.iter().take(topology.ap_count()).enumerate() {
        if !ap.state.start() {
            reject("duplicate-start");
        }
        let id = ap.id.load(Ordering::Acquire);
        if !send_ipi(lapic, id, 0xc500)
            || !delay_us(10_000)
            || !send_ipi(lapic, id, 0x8500)
            || !delay_us(200)
            || !send_ipi(lapic, id, 0x608)
            || !delay_us(200)
            || !send_ipi(lapic, id, 0x608)
        {
            ap.state.fail();
            reject("ipi-timeout");
        }
        if !wait_for(ap, StartupPhase::Reported) {
            ap.state.fail();
            reject("report-timeout");
        }
        let storage = ap.architecture.as_ptr();
        // SAFETY: address calculation only, on permanent disjoint AP storage;
        // no reference is formed to hardware-written GDT/TSS or the live stack.
        let (stack, gdt, tss) = unsafe {
            (
                Layout::new(ptr::addr_of!((*storage).stack) as u64, STACK).unwrap(),
                ptr::addr_of!((*storage).gdt) as u64,
                ptr::addr_of!((*storage).tss) as u64,
            )
        };
        if !stack.contains_stack_pointer(ap.stack.load(Ordering::Relaxed))
            || ap.root.load(Ordering::Relaxed) != root
            || ap.gdt.load(Ordering::Relaxed) != gdt
            || ap.tss.load(Ordering::Relaxed) != tss
            || ap.flags.load(Ordering::Relaxed) & (1 << 9) != 0
        {
            reject("report-state");
        }
        crate::serial::print("SMP_AP_REPORTED slot=");
        crate::serial::print_u64(index as u64);
        crate::serial::print(" apic_id=");
        crate::serial::print_u64(id as u64);
        crate::serial::println(" stack=private tables=private root=isolated if=0");
        ap.park_request.store(true, Ordering::Release);
        if !wait_for(ap, StartupPhase::Parked) {
            ap.state.fail();
            reject("park-timeout");
        }
        crate::serial::print("SMP_AP_PARKED slot=");
        crate::serial::print_u64(index as u64);
        crate::serial::print(" apic_id=");
        crate::serial::print_u64(id as u64);
        crate::serial::println(" scheduling=disabled");
    }
    crate::serial::print("SMP_PARK_READY discovered=");
    crate::serial::print_u64(topology.cpu_count() as u64);
    crate::serial::print(" parked=");
    crate::serial::print_u64(topology.ap_count() as u64);
    crate::serial::println(" active_runtime_cpus=1 resources=permanent");
    crate::arch::halt_loop();
}

fn prepare_tables() -> u64 {
    let mut claim = TABLES
        .try_claim()
        .unwrap_or_else(|_| reject("tables-claimed"));
    let tables = claim.as_mut_ptr();
    unsafe extern "C" {
        static __kernel_text_start: u8;
        static __kernel_text_end: u8;
        static __kernel_rodata_end: u8;
        static __kernel_data_end: u8;
    }
    let start = ptr::addr_of!(__kernel_text_start) as u64;
    let text_end = ptr::addr_of!(__kernel_text_end) as u64;
    let ro_end = ptr::addr_of!(__kernel_rodata_end) as u64;
    let end = ptr::addr_of!(__kernel_data_end) as u64;
    if end > 64 * 1024 * 1024 {
        reject("image-capacity");
    }
    // SAFETY: the BSP's unique irreversible claim initializes these static
    // tables before any AP can read CR3. Only immutable kernel/low mappings are
    // published; no runtime tree or allocator frame is shared. Hardware may
    // subsequently set A/D bits; Rust never accesses these entries again.
    unsafe {
        ptr::addr_of_mut!((*tables).root.0[0]).write(ptr::addr_of!((*tables).pdpt) as u64 | 3);
        ptr::addr_of_mut!((*tables).pdpt.0[0]).write(ptr::addr_of!((*tables).directory) as u64 | 3);
        for directory in 0..32 {
            ptr::addr_of_mut!((*tables).directory.0[directory])
                .write(ptr::addr_of!((*tables).leaves[directory]) as u64 | 3);
        }
        let mut address = start;
        while address < end {
            let flags = if address < text_end {
                1
            } else if address < ro_end {
                1 | NX
            } else {
                3 | NX
            };
            let directory = (address >> 21) as usize;
            let slot = ((address >> 12) & 511) as usize;
            ptr::addr_of_mut!((*tables).leaves[directory].0[slot]).write(address | flags);
            address += 4096;
        }
        ptr::addr_of_mut!((*tables).leaves[0].0[8]).write(LOW | 1);
        for ap in &APS {
            let storage = ap.architecture.as_ptr();
            for stack in [
                ptr::addr_of!((*storage).stack) as u64,
                ptr::addr_of!((*storage).emergency) as u64,
            ] {
                for guard in Layout::new(stack, STACK).unwrap().guards() {
                    ptr::addr_of_mut!(
                        (*tables).leaves[(guard >> 21) as usize].0[((guard >> 12) & 511) as usize]
                    )
                    .write(0);
                }
            }
        }
    }
    tables as u64
}

extern "sysv64" fn ap_entry(index: usize) -> ! {
    let Some(ap) = APS.get(index) else {
        crate::arch::halt_loop()
    };
    if core::arch::x86_64::__cpuid(1).ebx >> 24 != ap.id.load(Ordering::Acquire)
        || ap.state.phase() != StartupPhase::Starting
    {
        crate::arch::halt_loop();
    }
    let Ok(mut claim) = ap.architecture.try_claim() else {
        crate::arch::halt_loop()
    };
    let storage = claim.as_mut_ptr();
    // SAFETY: this physical AP alone owns its preselected permanent record.
    // The assembly uses only its stack; raw writes below touch disjoint tables.
    // IF is clear; the temporary low-page GDT remains valid until LGDT. LTR
    // busy-bit writes use this AP's private GDT. All IDT entries terminate in
    // assembly without entering BSP state. No Rust reference spans hardware use.
    unsafe {
        let stack = Layout::new(ptr::addr_of!((*storage).stack) as u64, STACK).unwrap();
        let emergency = Layout::new(ptr::addr_of!((*storage).emergency) as u64, STACK).unwrap();
        ptr::addr_of_mut!((*storage).tss.rsp).write_unaligned([stack.top, 0, 0]);
        ptr::addr_of_mut!((*storage).tss.ist).write_unaligned([emergency.top, 0, 0, 0, 0, 0, 0]);
        let tss = ptr::addr_of!((*storage).tss) as u64;
        let descriptor =
            103 | ((tss & 0xffffff) << 16) | (0x89 << 40) | (((tss >> 24) & 0xff) << 56);
        ptr::addr_of_mut!((*storage).gdt).write([
            0,
            0x00af9b000000ffff,
            0x00cf93000000ffff,
            descriptor,
            tss >> 32,
        ]);
        let gdt = TablePointer {
            limit: 39,
            base: ptr::addr_of!((*storage).gdt) as u64,
        };
        asm!("lgdt [{}]",in(reg) &gdt,options(readonly,nostack,preserves_flags));
        asm!("mov ax, 0x18", "ltr ax",out("ax") _,options(nostack,preserves_flags));
        let handler = ap_fatal as *const () as u64;
        let gate = u128::from(
            (handler & 0xffff) | (8 << 16) | (0x8e01 << 32) | (((handler >> 16) & 0xffff) << 48),
        ) | (u128::from(handler >> 32) << 64);
        for vector in 0..256 {
            ptr::addr_of_mut!((*storage).idt[vector]).write(gate);
        }
        let idt = TablePointer {
            limit: 4095,
            base: ptr::addr_of!((*storage).idt) as u64,
        };
        asm!("lidt [{}]",in(reg) &idt,options(readonly,nostack,preserves_flags));
        let mut observed_gdt = TablePointer { limit: 0, base: 0 };
        asm!("sgdt [{}]",in(reg) &mut observed_gdt,options(nostack,preserves_flags));
        let (rsp, root, flags, tr): (u64, u64, u64, u16);
        asm!("mov {}, rsp",out(reg) rsp,options(nomem,nostack,preserves_flags));
        asm!("mov {}, cr3",out(reg) root,options(nomem,nostack,preserves_flags));
        asm!("pushfq", "pop {}",out(reg) flags,options(preserves_flags));
        asm!("str {0:x}",out(reg) tr,options(nomem,nostack,preserves_flags));
        if tr != 0x18 {
            crate::arch::halt_loop();
        }
        ap.stack.store(rsp, Ordering::Relaxed);
        ap.root.store(root, Ordering::Relaxed);
        ap.flags.store(flags, Ordering::Relaxed);
        ap.gdt.store(observed_gdt.base, Ordering::Relaxed);
        ap.tss.store(tss, Ordering::Relaxed);
    }
    if SUPPRESS_REPORT || !ap.state.report() {
        crate::arch::halt_loop();
    }
    while !ap.park_request.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    if !ap.state.park() {
        crate::arch::halt_loop();
    }
    // No join/release path exists. Even failures retain all low/static backing.
    crate::arch::halt_loop()
}

#[unsafe(naked)]
unsafe extern "C" fn ap_fatal() -> ! {
    core::arch::naked_asm!("cli", "2:", "hlt", "jmp 2b");
}
fn wait_for(ap: &Ap, phase: StartupPhase) -> bool {
    for _ in 0..POLLS {
        if ap.state.phase() == phase {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}
fn read_msr(msr: u32) -> u64 {
    let (low, high): (u32, u32);
    // SAFETY: BSP admission checked CPUID MSR/APIC; this reads only IA32_APIC_BASE.
    unsafe {
        asm!("rdmsr",in("ecx") msr,out("eax") low,out("edx") high,options(nomem,nostack,preserves_flags));
    }
    u64::from(low) | (u64::from(high) << 32)
}
fn mmio_read(base: u64, offset: u64) -> u32 {
    // SAFETY: enabled xAPIC base matches validated MADT; fixed aligned offsets
    // use the QEMU firmware MMIO mapping. BSP alone operates the controller.
    unsafe { ((base + offset) as *const u32).read_volatile() }
}
fn mmio_write(base: u64, offset: u64, value: u32) {
    // SAFETY: same admitted xAPIC register extent as mmio_read; IF is clear,
    // destinations exclude BSP/broadcast and all delivery polling is bounded.
    unsafe {
        ((base + offset) as *mut u32).write_volatile(value);
    }
}
fn send_ipi(base: u64, id: u32, value: u32) -> bool {
    for _ in 0..POLLS {
        if mmio_read(base, 0x300) & (1 << 12) == 0 {
            mmio_write(base, 0x310, id << 24);
            mmio_write(base, 0x300, value);
            for _ in 0..POLLS {
                if mmio_read(base, 0x300) & (1 << 12) == 0 {
                    return true;
                }
                core::hint::spin_loop();
            }
            return false;
        }
        core::hint::spin_loop();
    }
    false
}
// PC-compatible PIT channel 2 one-shot. It is unused by this terminal image;
// restore the speaker gate/control byte on every path, including exhaustion.
fn delay_us(micros: u32) -> bool {
    let count = (u64::from(micros) * 1_193_182).div_ceil(1_000_000) as u16;
    // SAFETY: sole BSP, IF clear, no runtime device owners. Fixed PIT/speaker
    // ports, bounded polling, old speaker gate restored even on timeout.
    unsafe {
        let old: u8;
        asm!("in al, dx",in("dx") 0x61u16,out("al") old,options(nomem,nostack,preserves_flags));
        crate::arch::outb(0x61, old & !3);
        crate::arch::outb(0x43, 0xb0);
        crate::arch::outb(0x42, count as u8);
        crate::arch::outb(0x42, (count >> 8) as u8);
        crate::arch::outb(0x61, (old & !2) | 1);
        let mut done = false;
        for _ in 0..POLLS {
            let status: u8;
            asm!("in al, dx",in("dx") 0x61u16,out("al") status,options(nomem,nostack,preserves_flags));
            if status & 0x20 != 0 {
                done = true;
                break;
            }
            core::hint::spin_loop();
        }
        crate::arch::outb(0x61, old);
        done
    }
}
