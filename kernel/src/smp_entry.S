// Copied to the loader-reserved page at 0x8000. No stack is touched until the
// AP's physical CPUID identity selects its immutable 16-byte mailbox record.
.section .rodata.smp_entry,"a",@progbits
.balign 16
.global smp_trampoline_start
.global smp_trampoline_end
smp_trampoline_start:
.code16
    cli
    cld
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    lgdt [SMP_GDTR]
    mov eax, cr4
    or eax, 0x20
    mov cr4, eax
    mov eax, dword ptr [0x8f00]
    mov cr3, eax
    mov ecx, 0xc0000080
    rdmsr
    or eax, 0x900 // LME and NXE; required NX support checked before INIT.
    wrmsr
    mov eax, cr0
    or eax, 0x80010001 // paging, write-protect, protected mode
    mov cr0, eax
    .byte 0x66, 0xea
    .long 0x8000 + smp_long_entry - smp_trampoline_start
    .word 0x08
.code64
smp_long_entry:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov eax, 1
    cpuid
    shr ebx, 24
    mov esi, 0x8f20
    xor edi, edi
1:
    cmp ebx, dword ptr [rsi]
    je 2f
    add rsi, 16
    inc edi
    cmp edi, 4
    jb 1b
    jmp 3f
2:
    mov rsp, qword ptr [rsi + 8]
    xor ebp, ebp
    mov eax, 0x8f08
    call qword ptr [rax]
3:
    cli
    hlt
    jmp 3b
.balign 8
smp_boot_gdt:
    .quad 0
    .quad 0x00af9b000000ffff
    .quad 0x00cf93000000ffff
smp_boot_gdtr:
    .word 23
    .long 0x8000 + smp_boot_gdt - smp_trampoline_start
.set SMP_GDTR, 0x8000 + smp_boot_gdtr - smp_trampoline_start
smp_trampoline_end:
.code64
