// Validation-only ELF executes real process termination through int 0x80.
.pushsection .rodata
.balign 16
.global genos_service_probe_elf
genos_service_probe_elf:
    .byte 0x7f, 0x45, 0x4c, 0x46, 2, 1, 1
    .zero 9
    .short 2, 62
    .long 1
    .quad {user_code}, 64, 0
    .long 0
    .short 64, 56, 2, 0, 0, 0
    .long 1, 5
    .quad 4096, {user_code}, {user_code}
    .quad genos_service_code_end - genos_service_code
    .quad genos_service_code_end - genos_service_code, 4096
    .long 1, 6
    .quad 8192, {user_data}, {user_data}, 17, 4096, 4096
    .zero 4096 - (. - genos_service_probe_elf)
genos_service_code:
    cmp edi, 4
    je authority
    cmp edi, 1
    je failed_exit
    cmp edi, 2
    je fault
    cmp edi, 3
    je clean_exit
genos_service_hold:
    xor edi, edi
    xor esi, esi
    xor edx, edx
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    mov eax, 3
    int 0x80
    jmp genos_service_hold
// Exercise every denied call in 0..256 eight times through the real entry.
// Allowed calls are checked separately below; no denied call may return the
// decoder's unknown-call error or publish an event/resource/output.
authority:
    mov r12, rsi
    mov rbx, rdx
    mov r14d, 8
authority_round:
    mov r15d, 5
authority_call:
    cmp r15d, 6
    je authority_next
    cmp r15d, 10
    je authority_next
    cmp r15d, 21
    je authority_next
    cmp r15d, 22
    je authority_next
    cmp r15d, 23
    je authority_next
    cmp r15d, 51
    je authority_next
    xor edi, edi
    xor esi, esi
    xor edx, edx
    xor r10d, r10d
    xor r8d, r8d
    xor r9d, r9d
    cmp r15d, 5
    jne authority_read
    mov rdi, {user_data}
    mov esi, 1
authority_read:
    cmp r15d, 11
    jne authority_connect
    mov rdi, {user_data}
    mov esi, 17
    mov rdx, {user_data} + 64
    mov r10d, 8
authority_connect:
    cmp r15d, 20
    jne authority_socket
    mov rdi, rbx
authority_socket:
    cmp r15d, 38
    jne authority_enter
    mov edi, 1
authority_enter:
    mov rax, r15
    int 0x80
    cmp rax, -2
    jne failed_exit
authority_next:
    inc r15d
    cmp r15d, 256
    jne authority_call
    dec r14d
    jnz authority_round
// A forged handle fails without consuming the queued message.
    mov rdi, r12
    xor rdi, 0x100
    mov rsi, {user_data} + 64
    mov edx, 16
    xor r10d, r10d
    xor r8d, r8d
    xor r9d, r9d
    mov eax, 22
    int 0x80
    cmp rax, -2
    jne failed_exit
    mov rdi, r12
    mov rsi, {user_data} + 64
    mov edx, 16
    mov eax, 22
    int 0x80
    cmp rax, 16
    jne failed_exit
    mov rax, {user_data} + 64
    cmp qword ptr [rax], 240
    jne failed_exit
    cmp qword ptr [rax + 8], 123
    jne failed_exit
// Receive authority cannot be used as send authority.
    mov rdi, r12
    xor esi, esi
    xor edx, edx
    mov eax, 21
    int 0x80
    cmp rax, -2
    jne failed_exit
    mov rdi, r12
    mov eax, 23
    int 0x80
    test rax, rax
    jnz failed_exit
    mov rdi, r12
    mov rsi, {user_data} + 64
    mov edx, 16
    mov eax, 22
    int 0x80
    cmp rax, -2
    jne failed_exit
    mov rax, {user_data} + 32
    mov qword ptr [rax], 1960
    mov rdi, rax
    mov esi, 8
    xor edx, edx
    mov eax, 4
    int 0x80
    cmp rax, 1960
    jne failed_exit
    jmp clean_exit
failed_exit:
    mov edi, 7
    jmp exit
clean_exit:
    xor edi, edi
exit:
    xor esi, esi
    xor edx, edx
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    mov eax, 2
    int 0x80
fault:
    ud2
genos_service_code_end:
    .zero 8192 - (. - genos_service_probe_elf)
    .ascii "/USER/SERVICE.TXT"
.global genos_service_probe_elf_end
genos_service_probe_elf_end:
.popsection
