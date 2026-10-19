.macro stream_syscall number
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    .if \number != 57 && \number != 58
        xor edx, edx
    .endif
    .if \number != 56 && \number != 57 && \number != 58 && \number != 59 && \number != 61
        xor esi, esi
    .endif
    .if \number == 3
        xor edi, edi
    .endif
    mov eax, \number
    int 0x80
.endm
// Production loader and int 0x80 fixture; no kernel call enters these bytes.
.pushsection .rodata
.balign 16
.global genos_stream_probe_elf
genos_stream_probe_elf:
    .byte 0x7f, 0x45, 0x4c, 0x46, 2, 1, 1
    .zero 9
    .short 2, 62
    .long 1
    .quad {user_code}, 64, 0
    .long 0
    .short 64, 56, 2, 0, 0, 0
    .long 1, 5
    .quad 4096, {user_code}, {user_code}
    .quad genos_stream_code_end - genos_stream_code
    .quad genos_stream_code_end - genos_stream_code, 4096
    .long 1, 6
    .quad 8192, {user_data}, {user_data}, 16, 4096, 4096
    .zero 4096 - (. - genos_stream_probe_elf)
genos_stream_code:
    movabs rbx, {user_data}
    test rdi, rdi
    jz local
    cmp edi, 1
    je waiter
    cmp edi, 6
    je cancel
    cmp edi, 7
    je file_empty
    cmp edi, 3
    je fail
    cmp edi, 4
    je done
hold:
    stream_syscall 3
    jmp hold
// S2.2 file authority matrix. Empty I/O must ignore null/extreme pointers,
// including while every file slot is occupied. The kernel supplies exact owned,
// wrong-rights/type, foreign and stale handles with expected results.
file_empty:
    mov ebp, 20
    lea r12, [rbx + 128]
    mov r13d, 8
file_empty_case:
    xor r14d, r14d
file_empty_address:
    mov rdi, [r12]
    mov rsi, r14
    xor edx, edx
    // Unlike stream_syscall, preserve the deliberately invalid address.
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    mov eax, 13
    int 0x80
    cmp rax, [r12 + 8]
    jne fail
    mov rdi, [r12]
    mov rsi, r14
    xor edx, edx
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    mov eax, 17
    int 0x80
    cmp rax, [r12 + 16]
    jne fail
    // Test addresses 0, 1 and u64::MAX without dereferencing any of them.
    test r14, r14
    jnz file_empty_last
    inc r14
    jmp file_empty_address
file_empty_last:
    cmp r14, 1
    jne file_empty_next
    mov r14, -1
    jmp file_empty_address
file_empty_next:
    add r12, 24
    dec r13
    jnz file_empty_case
    // Close the read/write file, then repeat the same calls on its stale token.
    cmp ebp, 21
    je done
    mov ebp, 21
    mov rdi, [rbx + 128]
    stream_syscall 15
    test rax, rax
    jne fail
    mov qword ptr [rbx + 136], -2
    mov qword ptr [rbx + 144], -2
    lea r12, [rbx + 128]
    mov r13d, 1
    jmp file_empty_case
cancel:
    mov rdi, [rbx + 64]
    stream_syscall 60
    test rax, rax
    jne fail
    jmp done
waiter:
    mov rdi, [rbx + 96]
    test rdi, rdi
    jz parked_wait
    mov rsi, [rbx + 104]
    stream_syscall 61
    test rax, rax
    jne fail
parked_wait:
    mov rdi, [rbx + 64]
    mov esi, 100
    stream_syscall 59
    cmp rax, [rbx + 80]
    jne fail
    jmp done
local:
    mov ebp, 1
    // Runtime callers pass stack locals: create and byte copies must admit them.
    sub rsp, 32
    mov rdi, rsp
    mov esi, 16
    stream_syscall 56
    test rax, rax
    jne fail
    mov byte ptr [rsp + 16], 0x6b
    mov rdi, [rsp + 8]
    lea rsi, [rsp + 16]
    mov edx, 1
    stream_syscall 58
    cmp rax, 1
    jne fail
    mov rdi, [rsp]
    lea rsi, [rsp + 24]
    stream_syscall 57
    cmp rax, 1
    jne fail
    cmp byte ptr [rsp + 24], 0x6b
    jne fail
    mov rdi, [rsp]
    stream_syscall 15
    test rax, rax
    jne fail
    mov rdi, [rsp + 8]
    stream_syscall 15
    test rax, rax
    jne fail
    mov ebp, 2
    // Heap copy-out is admitted only through live owned mappings.
    mov edi, 1
    stream_syscall 52
    test rax, rax
    js fail
    mov r15, rax
    lea rdi, [r15 + 4088]
    mov esi, 16
    stream_syscall 56
    cmp rax, -2
    jne fail
    mov rdi, r15
    stream_syscall 56
    test rax, rax
    jne fail
    mov byte ptr [r15 + 16], 0x7c
    mov rdi, [r15 + 8]
    lea rsi, [r15 + 16]
    mov edx, 1
    stream_syscall 58
    cmp rax, 1
    jne fail
    mov rdi, [r15]
    lea rsi, [r15 + 24]
    stream_syscall 57
    cmp rax, 1
    jne fail
    cmp byte ptr [r15 + 24], 0x7c
    jne fail
    mov rdi, [r15]
    stream_syscall 15
    test rax, rax
    jne fail
    mov rdi, [r15 + 8]
    stream_syscall 15
    test rax, rax
    jne fail
    mov ebp, 3
    // A failed create copy-out must not reserve pool or registry capacity.
    mov rdi, -1
    mov esi, 16
    stream_syscall 56
    cmp rax, -2
    jne fail
    lea rdi, [rbx + 64]
    mov esi, 16
    stream_syscall 56
    test rax, rax
    jne fail
    mov r12, [rbx + 64]
    mov r13, [rbx + 72]
    mov qword ptr [rbx + 256], 0x12345678
    mov ebp, 4
    // Oversized user transfer rejects before changing bytes.
    mov rdi, r13
    lea rsi, [rbx + 256]
    mov edx, 129
    stream_syscall 58
    cmp rax, -2
    jne fail
    mov edx, 40
    stream_syscall 58
    cmp rax, 32
    jne fail
    stream_syscall 58
    cmp rax, -4
    jne fail
    mov ebp, 5
    // Read copy-out crosses the end of the sole data page: no consumption.
    mov rdi, r12
    lea rsi, [rbx + 4090]
    mov edx, 32
    stream_syscall 57
    cmp rax, -2
    jne fail
    lea rsi, [rbx + 512]
    mov edx, 7
    stream_syscall 57
    cmp rax, 7
    jne fail
    cmp dword ptr [rbx + 512], 0x12345678
    jne fail
    // This span passes syscall shape/overflow checks and handle admission, but
    // crosses the live data page into an unmapped page. Failed copy-in must not
    // publish even its readable prefix while stream space is available.
    mov rdi, r13
    lea rsi, [rbx + 4090]
    mov edx, 7
    stream_syscall 58
    cmp rax, -2
    jne fail
    mov rdi, r12
    lea rsi, [rbx + 512]
    mov edx, 32
    stream_syscall 57
    cmp rax, 25
    jne fail
    stream_syscall 57
    cmp rax, -4
    jne fail
    mov ebp, 6
    // Immediate readiness, terminal readiness and drained EOF.
    mov rdi, r13
    xor esi, esi
    stream_syscall 59
    cmp rax, 1
    jne fail
    stream_syscall 15
    test rax, rax
    jne fail
    mov rdi, r12
    stream_syscall 59
    cmp rax, 2
    jne fail
    lea rsi, [rbx + 512]
    mov edx, 32
    stream_syscall 57
    test rax, rax
    jne fail
    stream_syscall 15
    test rax, rax
    jne fail
    mov ebp, 7
    // Two pairs exhaust the per-process budget; close restores admission.
    xor r14d, r14d
create_loop:
    lea rdi, [rbx + r14 + 1024]
    mov esi, 16
    stream_syscall 56
    test rax, rax
    jne fail
    add r14, 16
    cmp r14, 32
    jb create_loop
    lea rdi, [rbx + 1200]
    mov esi, 16
    stream_syscall 56
    cmp rax, -3
    jne fail
    xor r14d, r14d
close_loop:
    mov rdi, [rbx + r14 + 1024]
    stream_syscall 15
    test rax, rax
    jne fail
    add r14, 8
    cmp r14, 32
    jb close_loop
    lea rdi, [rbx + 64]
    mov esi, 16
    stream_syscall 56
    test rax, rax
    jne fail
    mov rdi, r12
    lea rsi, [rbx + 512]
    mov edx, 1
    stream_syscall 57
    cmp rax, -2
    jne fail
    mov ebp, 8
    // Broken-peer write is a distinct error; terminal readiness is level based.
    mov rdi, [rbx + 64]
    stream_syscall 15
    test rax, rax
    jne fail
    mov rdi, [rbx + 72]
    lea rsi, [rbx + 256]
    mov edx, 1
    stream_syscall 58
    cmp rax, -7
    jne fail
    xor esi, esi
    stream_syscall 59
    cmp rax, 3
    jne fail
    // Leave the writer open to test real exit cleanup.
done:
    xor edi, edi
    stream_syscall 2
fail:
    ud2
genos_stream_code_end:
    .zero 8192 - (. - genos_stream_probe_elf)
    .quad 0, 0
.global genos_stream_probe_elf_end
genos_stream_probe_elf_end:
.popsection
