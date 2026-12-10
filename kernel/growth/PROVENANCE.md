# Pinned littlefs source

Unmodified upstream v2.11.3 source, commit
`6cb4e86540eca0d9ba62500a298385c9d863c8be`, downloaded from
`https://raw.githubusercontent.com/littlefs-project/littlefs/6cb4e86540eca0d9ba62500a298385c9d863c8be/`
on 2026-10-20. The five files below retain upstream BSD-3-Clause terms.
`growth_config.h` derives utility functions and CRC from those sources; its
freestanding string helpers and `growth.c`/`growth.h` are the GenOS boundary.

SHA-256:

```text
a36d6a095785ddea9571d541d68d3e4ef01d5b255a99d17d3f07fb6ea60ea132  lfs.c
b1befd7288d08815accc8f9af744c55686c0b9e3ac0061c32ceee38a1b3eb96d  lfs.h
f2fbde533670560434bd9f5a547174cc7c5a4670a02c47b4bd85180dced8b2ec  lfs_util.c
548d46aa524dc7449e16739286c1a422a52f9de727ff0be0c2ffc5593f5ca981  lfs_util.h
0cb4ff1daf5fdc1359c6a6ee3116092f08fc100c9d58b1b77ab17bfd801f856d  LICENSE.md
```

Build all provider translation units with `-DLFS_CONFIG=growth_config.h`,
`-I kernel/growth`, `-std=c11 -ffreestanding -fno-builtin
-fno-stack-protector -Wall -Wextra -Werror`. The custom configuration defines
`LFS_NO_MALLOC`, removes hosted libc dependencies and retains invariant traps.
Compile `lfs.c`, `lfs_util.c`, and `growth.c`; `smoke.c` is host-only.
Bare-metal builds additionally use `--target=x86_64-unknown-none-elf`,
`-mno-red-zone -mcmodel=large -fno-pic -mgeneral-regs-only -msoft-float
-mno-sse -mno-sse2 -mno-mmx`. The kernel must not consume live userspace
floating-point state. The integration check rejects SIMD/x87 assembly and
unresolved symbols across the three freestanding objects.

The state address must stay fixed from initialization through disposal because
littlefs stores internal cache/config/list pointers. Rust must pin the owned
storage and serialize all calls. A synchronous operation scope may group open/write and sync calls under one
borrowed callback context. The caller must explicitly bind a null context on
every success/error path before the borrowed context is released.
`gfs_init` is only valid for uninitialized or fully unmounted/disposed storage.
All non-init entry points require valid initialized state and valid C pointer
arguments. No pointer or slot from this C interface is user authority.

`gfs_dispose_file` intentionally drops unsynchronized changes. In pinned
`lfs.c`, `lfs_file_close_` skips sync under `LFS_F_ERRED`, unlinks the file, and
only frees the cache when `cfg->buffer` is null. This wrapper always supplies
owned static caches. It sets that flag before close; disposal and unmount have
no device callbacks, including when dirty files remain. Durable acknowledgment
requires an explicit successful `gfs_sync_file` followed by the wrapper's policy.

Local boundary check on 2026-10-20: all provider sources compiled for
`x86_64-unknown-none-elf` with the flags above. Host `smoke.c` passed a 1 MiB
chunked write/sync/unmount/remount/read comparison, all 16 slots, slot-17
refusal before creation, dirty-file no-I/O disposal, and no-I/O unmount.
The same smoke passed native AddressSanitizer and UndefinedBehaviorSanitizer
(`-fsanitize=address,undefined -fno-omit-frame-pointer`), including invalid
geometry, create-exclusive refusal and oversized I/O refusal without callbacks.
This is a C boundary result, not guest provider activation or recovery evidence.

Reproduce the host boundary regression:

```sh
clang -std=c11 -ffreestanding -fno-builtin -DLFS_CONFIG=growth_config.h \
  -I kernel/growth -Wall -Wextra -Werror kernel/growth/growth.c \
  kernel/growth/lfs.c kernel/growth/lfs_util.c kernel/growth/smoke.c \
  -o /private/tmp/genos-growth-smoke
/private/tmp/genos-growth-smoke
```
