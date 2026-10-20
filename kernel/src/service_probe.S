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
    .quad 8192, {user_data}, {user_data}, 16, 4096, 4096
    .zero 4096 - (. - genos_service_probe_elf)
genos_service_code:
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
    .quad 0, 0
.global genos_service_probe_elf_end
genos_service_probe_elf_end:
.popsection
