//! BSP-only process entry/return through the CPU architecture backing. No Rust
//! reference covers these assembly-owned slots.
//! ContextSlot::run claims exclusive entry before CR3 activation; only its
//! suspended callback invokes the trampoline with IF clear. Entry guard admits
//! one Rust callback, and assembly accesses xstate/selectors outside that borrow.
//! All four raw slots retire before kernel-root restoration and unpublication.
use super::UserContext;
use core::arch::global_asm;

global_asm!(
    r#"
    .global genos_enter_user_context
genos_enter_user_context:
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15
    pushfq
    mov [rip + {cpu_arch} + {return_rsp}], rsp
    lea rax, [rip + genos_user_return]
    mov [rip + {cpu_arch} + {return_rip}], rax

    // RSI is the private aligned 512-byte image, RDX the private selectors.
    // Both remain supervisor-mapped and immovable until the BSP trampoline,
    // with IF clear outside Ring 3. Only CPU-captured or initial selectors enter.
    mov [rip + {cpu_arch} + {return_xstate}], rsi
    mov [rip + {cpu_arch} + {return_segments}], rdx
    fxrstor64 [rsi]
    mov ds, [rdx + {seg_ds}]
    mov es, [rdx + {seg_es}]
    mov fs, [rdx + {seg_fs}]
    mov gs, [rdx + {seg_gs}]

    mov rbx, rdi
    push qword ptr [rbx + {ctx_ss}]
    push qword ptr [rbx + {ctx_rsp}]
    push qword ptr [rbx + {ctx_rflags}]
    push qword ptr [rbx + {ctx_cs}]
    push qword ptr [rbx + {ctx_rip}]
    mov r15, [rbx + {ctx_r15}]
    mov r14, [rbx + {ctx_r14}]
    mov r13, [rbx + {ctx_r13}]
    mov r12, [rbx + {ctx_r12}]
    mov r11, [rbx + {ctx_r11}]
    mov r10, [rbx + {ctx_r10}]
    mov r9, [rbx + {ctx_r9}]
    mov r8, [rbx + {ctx_r8}]
    mov rsi, [rbx + {ctx_rsi}]
    mov rbp, [rbx + {ctx_rbp}]
    mov rdx, [rbx + {ctx_rdx}]
    mov rcx, [rbx + {ctx_rcx}]
    mov rdi, [rbx + {ctx_rdi}]
    mov rax, [rbx + {ctx_rax}]
    mov rbx, [rbx + {ctx_rbx}]
    iretq

genos_user_return:
    popfq
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    ret

    .global genos_syscall_stub
genos_syscall_stub:
    cld
    push rax
    push rcx
    push rdx
    push rbx
    push rbp
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15
    pushfq
    and qword ptr [rsp], -262145
    popfq
    mov eax, 128
    mov rdi, rsp
    mov edx, 0
    call genos_entry_claim
    call genos_save_user_xstate
    mov rdi, rsp
    and rsp, -16
    sub rsp, 16
    mov [rsp], rdi
    call genos_syscall_rust
    mov rsp, [rsp]
    test rax, rax
    jz 3f
    call genos_entry_release
    jmp genos_leave_userspace
3:
    call genos_restore_user_xstate
    call genos_entry_release
    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rbp
    pop rbx
    pop rdx
    pop rcx
    pop rax
    iretq

    .global genos_leave_userspace
genos_leave_userspace:
    // Every Ring 3 entry saved xstate before calling Rust. Do not save again:
    // only the entry capture is authoritative for the interrupted process.
    mov qword ptr [rip + {cpu_arch} + {return_xstate}], 0
    mov qword ptr [rip + {cpu_arch} + {return_segments}], 0
    // ContextSlot admits one dispatch; retire every assembly pointer before
    // restoring the suspended coordinator stack. RAX/RDX are caller-saved in
    // this void C trampoline and the return epilogue restores callee-saved GPRs.
    mov rdx, [rip + {cpu_arch} + {return_rsp}]
    mov rax, [rip + {cpu_arch} + {return_rip}]
    mov qword ptr [rip + {cpu_arch} + {return_rsp}], 0
    mov qword ptr [rip + {cpu_arch} + {return_rip}], 0
    mov rsp, rdx
    jmp rax

    // Assembly-only helpers: caller already saved RAX, and the linked kernel
    // target forbids compiler-generated floating-point/SIMD instructions.
    // They preserve all other GPRs and flags, and use only the current BSP's
    // kernel-owned aligned image and selector image. Flat GDT/null LDT and
    // disabled FSGSBASE keep all visible-selector loads at base zero. Kernel-
    // origin IRQs never call these helpers; unexpected restore faults halt.
    .global genos_save_user_xstate
genos_save_user_xstate:
    mov rax, [rip + {cpu_arch} + {return_xstate}]
    fxsave64 [rax]
    mov rax, [rip + {cpu_arch} + {return_segments}]
    mov [rax + {seg_ds}], ds
    mov [rax + {seg_es}], es
    mov [rax + {seg_fs}], fs
    mov [rax + {seg_gs}], gs
    // Rust always sees the flat kernel selectors. MOV leaves flags intact.
    mov eax, {kernel_data}
    mov ds, ax
    mov es, ax
    mov eax, 0
    mov fs, ax
    mov gs, ax
    ret

    .global genos_restore_user_xstate
genos_restore_user_xstate:
    mov rax, [rip + {cpu_arch} + {return_xstate}]
    fxrstor64 [rax]
    mov rax, [rip + {cpu_arch} + {return_segments}]
    mov ds, [rax + {seg_ds}]
    mov es, [rax + {seg_es}]
    mov fs, [rax + {seg_fs}]
    mov gs, [rax + {seg_gs}]
    ret

    // Observe retirement as scalar bits, never as Rust references. Only called
    // after the void trampoline returns on the suspended coordinator stack.
    .global genos_user_entry_retired
genos_user_entry_retired:
    mov rax, [rip + {cpu_arch} + {return_rsp}]
    or rax, [rip + {cpu_arch} + {return_rip}]
    or rax, [rip + {cpu_arch} + {return_xstate}]
    or rax, [rip + {cpu_arch} + {return_segments}]
    test rax, rax
    sete al
    movzx eax, al
    ret

    .section .text
"#,
    ctx_r15 = const core::mem::offset_of!(UserContext, r15),
    ctx_r14 = const core::mem::offset_of!(UserContext, r14),
    ctx_r13 = const core::mem::offset_of!(UserContext, r13),
    ctx_r12 = const core::mem::offset_of!(UserContext, r12),
    ctx_r11 = const core::mem::offset_of!(UserContext, r11),
    ctx_r10 = const core::mem::offset_of!(UserContext, r10),
    ctx_r9 = const core::mem::offset_of!(UserContext, r9),
    ctx_r8 = const core::mem::offset_of!(UserContext, r8),
    ctx_rdi = const core::mem::offset_of!(UserContext, rdi),
    ctx_rsi = const core::mem::offset_of!(UserContext, rsi),
    ctx_rbp = const core::mem::offset_of!(UserContext, rbp),
    ctx_rbx = const core::mem::offset_of!(UserContext, rbx),
    ctx_rdx = const core::mem::offset_of!(UserContext, rdx),
    ctx_rcx = const core::mem::offset_of!(UserContext, rcx),
    ctx_rax = const core::mem::offset_of!(UserContext, rax),
    ctx_rip = const core::mem::offset_of!(UserContext, rip),
    ctx_cs = const core::mem::offset_of!(UserContext, cs),
    ctx_rflags = const core::mem::offset_of!(UserContext, rflags),
    ctx_rsp = const core::mem::offset_of!(UserContext, rsp),
    ctx_ss = const core::mem::offset_of!(UserContext, ss),
    seg_ds = const core::mem::offset_of!(kernel::segments::State, ds),
    seg_es = const core::mem::offset_of!(kernel::segments::State, es),
    seg_fs = const core::mem::offset_of!(kernel::segments::State, fs),
    seg_gs = const core::mem::offset_of!(kernel::segments::State, gs),
    kernel_data = const 0x10,
    cpu_arch = sym crate::cpu::BSP_ARCH,
    return_rsp = const core::mem::offset_of!(crate::arch::Architecture, user_return)
        + core::mem::offset_of!(kernel::cpu_entry::ReturnState, rsp),
    return_rip = const core::mem::offset_of!(crate::arch::Architecture, user_return)
        + core::mem::offset_of!(kernel::cpu_entry::ReturnState, rip),
    return_xstate = const core::mem::offset_of!(crate::arch::Architecture, user_return)
        + core::mem::offset_of!(kernel::cpu_entry::ReturnState, xstate),
    return_segments = const core::mem::offset_of!(crate::arch::Architecture, user_return)
        + core::mem::offset_of!(kernel::cpu_entry::ReturnState, segments),
);

unsafe extern "C" {
    fn genos_enter_user_context(
        context: *const UserContext,
        xstate: *mut kernel::xstate::State,
        segments: *mut kernel::segments::State,
    );
    pub(super) fn genos_syscall_stub();
    fn genos_user_entry_retired() -> u64;
}
/// Enter only inside the admitted BSP's ContextSlot publication, with IF clear.
///
/// # Safety
/// `context` must point to a live, valid immutable saved-frame snapshot until
/// the trampoline returns; run_slice supplies its local copy. The xstate and
/// segment pointers refer to the same live stationary published process.
/// The coordinator suspends all process references while published;
/// assembly accesses fields only outside scoped Rust entry borrows. The caller
/// restores the kernel root before retiring publication. Emergency entry halts.
pub(super) unsafe fn enter(
    context: *const UserContext,
    xstate: *mut kernel::xstate::State,
    segments: *mut kernel::segments::State,
) {
    if crate::arch::interrupts_enabled() {
        crate::serial::println("USER_ENTRY_CONTEXT_REJECTED policy=halt");
        crate::arch::halt_loop();
    }
    #[cfg(feature = "performance-metrics")]
    crate::performance::leave(true);
    // SAFETY: the caller holds the one current-process publication with IF
    // clear and supplies the original live field pointers under this contract.
    unsafe { genos_enter_user_context(context, xstate, segments) };
    // SAFETY: the trampoline has returned and no Rust borrow of these assembly
    // words exists. IF is still clear; this reads bits without dereferencing any
    // consumed pointer. Refusal halts before root/publication retirement.
    if unsafe { genos_user_entry_retired() } != 1 {
        crate::serial::println("USER_ENTRY_RETIREMENT_REJECTED policy=halt");
        crate::arch::halt_loop();
    }
}
