// A complete stored APP and Ring 3 parent/child fixture. Only validation links it.
.macro spawn_call number
    xor r10d, r10d
    xor r8d, r8d
    xor r9d, r9d
    mov eax, \number
    int 0x80
.endm
.pushsection .rodata
.balign 16
.global genos_spawn_storage
genos_spawn_storage:
    .ascii "GRD1"
    .long 1
    .short 9
    .long genos_spawn_elf_end - genos_spawn_elf + 32
    .ascii "SPAWN.APP"
    .ascii "GAPP0001"
    .quad 19, 2, 16
.global genos_spawn_elf
genos_spawn_elf:
    .byte 0x7f, 0x45, 0x4c, 0x46, 2, 1, 1
    .zero 9
    .short 2, 62
    .long 1
    .quad {user_code}, 64, 0
    .long 0
    .short 64, 56, 2, 0, 0, 0
    .long 1, 5
    .quad 4096, {user_code}, {user_code}
    .quad spawn_code_end - spawn_code, spawn_code_end - spawn_code, 4096
    .long 1, 6
    .quad 8192, {user_data}, {user_data}, 153, 4096, 4096
    .zero 4096 - (. - genos_spawn_elf)
spawn_code:
    movabs rbx, {user_data}
    cmp edi, 1
    je spawn_child
    cmp edi, 2
    je spawn_hold
    cmp qword ptr [rbx + 88], 0
    je spawn_original
    mov rdi, [rbx + 80]
    lea rsi, [rbx + 128]
    mov edx, 752
    mov r10, [rbx + 88]
    xor r8d, r8d
    xor r9d, r9d
    mov eax, 71
    int 0x80
    cmp rax, -16
    ja spawn_fail
    jmp spawn_hold
spawn_original:
    // Compatibility, whole-range copy-in, version and late stdio denial.
    mov edi, 19
    mov esi, 2
    mov edx, 16
    spawn_call 51
    test rax, rax
    jnz spawn_fail
    mov rdi, [rbx + 80]
    mov rsi, -1
    mov edx, 752
    spawn_call 63
    cmp rax, -2
    jne spawn_fail
    mov rdi, [rbx + 80]
    lea rsi, [rbx + 4088]
    mov edx, 752
    spawn_call 63
    cmp rax, -2
    jne spawn_fail
    mov qword ptr [rbx + 128], 2
    mov rdi, [rbx + 80]
    lea rsi, [rbx + 128]
    mov edx, 752
    spawn_call 63
    cmp rax, -6
    jne spawn_fail
    mov qword ptr [rbx + 128], 1
    mov r12, [rbx + 168]
    mov rax, [rbx + 160]
    mov [rbx + 168], rax
    mov rdi, [rbx + 80]
    lea rsi, [rbx + 128]
    mov edx, 752
    spawn_call 63
    cmp rax, -2
    jne spawn_fail
    mov [rbx + 168], r12
    mov rdi, [rbx + 80]
    lea rsi, [rbx + 128]
    mov edx, 752
    spawn_call 63
    cmp rax, -16
    ja spawn_fail
    mov [rbx + 64], rax
    mov qword ptr [rbx + 72], 1
spawn_hold:
    xor edi, edi
    xor esi, esi
    xor edx, edx
    spawn_call 3
    jmp spawn_hold
spawn_child:
    mov r12, rsi
    cmp byte ptr [r12 + 240], 'g'
    jne spawn_standard_child
    mov rdi, rcx
    lea rsi, [rbx + 256]
    mov edx, 32
    spawn_call 14
    cmp eax, 32
    jne spawn_fail
    cmp qword ptr [rbx + 280], 1
    jne spawn_fail
    xor edi, edi
    jmp spawn_exit
spawn_standard_child:
    cmp edx, 752
    jne spawn_fail
    mov rax, rsp
    and eax, 15
    cmp eax, 8
    jne spawn_fail
    cmp qword ptr [r12], 1
    jne spawn_fail
    cmp qword ptr [r12 + 8], 0
    jne spawn_fail
    cmp qword ptr [r12 + 16], 0
    jne spawn_fail
    cmp qword ptr [r12 + 72], 3
    jne spawn_fail
    cmp qword ptr [r12 + 80], 2
    jne spawn_fail
    cmp qword ptr [r12 + 88], 1
    jne spawn_fail
    cmp qword ptr [r12 + 96], 16
    jne spawn_fail
    cmp qword ptr [r12 + 112], 2
    jne spawn_fail
    cmp qword ptr [r12 + 120], 3
    jne spawn_fail
    cmp qword ptr [r12 + 128], 9
    jne spawn_fail
    cmp word ptr [r12 + 241], 0
    jne spawn_fail
    cmp dword ptr [r12 + 243], 0x206f7774
    jne spawn_fail
    cmp word ptr [r12 + 247], 0x00ff
    jne spawn_fail
    cmp dword ptr [r12 + 249], 0x4b003d4b
    jne spawn_fail
    cmp word ptr [r12 + 253], 0xfe3d
    jne spawn_fail
    cmp byte ptr [r12 + 255], 0
    jne spawn_fail
    // Legacy output/network/endpoint discovery confer no ambient authority.
    lea rdi, [rbx + 128]
    mov esi, 3
    xor edx, edx
    spawn_call 5
    cmp rax, -2
    jne spawn_fail
    xor edi, edi
    xor esi, esi
    spawn_call 19
    cmp rax, -2
    jne spawn_fail
    mov edi, 1
    xor esi, esi
    spawn_call 38
    cmp rax, -2
    jne spawn_fail
    mov edi, 1
    spawn_call 20
    cmp rax, -2
    jne spawn_fail
    lea rdi, [rbx + 145]
    mov esi, 8
    spawn_call 54
    cmp rax, -2
    jne spawn_fail
    // READ cwd cannot mint WRITE or MANAGE file capabilities.
    lea rdi, [rbx + 145]
    mov esi, 8
    mov edx, 3
    spawn_call 16
    cmp rax, -2
    jne spawn_fail
    lea rdi, [rbx + 145]
    mov esi, 8
    mov edx, 5
    spawn_call 16
    cmp rax, -2
    jne spawn_fail
    // The six initial leaves consume the continuing page budget.
    mov edi, 1
    xor esi, esi
    xor edx, edx
    spawn_call 52
    cmp rax, -3
    jne spawn_fail
    // Absolute namespace escape fails before any VFS request is queued.
    lea rdi, [rbx + 134]
    mov esi, 11
    xor edx, edx
    spawn_call 12
    cmp rax, -2
    jne spawn_fail
    // Read prequeued input and write independent exact output/error records.
    mov rdi, [r12 + 24]
    lea rsi, [rbx + 200]
    mov edx, 2
    spawn_call 57
    cmp eax, 2
    jne spawn_fail
    cmp word ptr [rbx + 200], 0x6e69
    jne spawn_fail
    mov rdi, [r12 + 32]
    lea rsi, [rbx + 128]
    mov edx, 3
    spawn_call 58
    cmp eax, 3
    jne spawn_fail
    mov rdi, [r12 + 40]
    lea rsi, [rbx + 131]
    mov edx, 3
    spawn_call 58
    cmp eax, 3
    jne spawn_fail
    cmp byte ptr [r12 + 240], 'f'
    je spawn_fault
    cmp byte ptr [r12 + 240], 'h'
    je spawn_hold
    xor edi, edi
    jmp spawn_exit
spawn_fault:
    ud2
spawn_fail:
    mov edi, 91
spawn_exit:
    xor esi, esi
    xor edx, edx
    spawn_call 2
    ud2
spawn_code_end:
    .zero 8192 - (. - genos_spawn_elf)
    .zero 128
    .ascii "outerr/README.TXT"
    .ascii "FILE.TXT"
.global genos_spawn_elf_end
genos_spawn_elf_end:
.global genos_spawn_storage_end
genos_spawn_storage_end:
.popsection
