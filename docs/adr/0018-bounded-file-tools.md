# ADR-0018: Publish bounded file-tool commands in one storage transaction

- **Status:** Implemented; current local evidence is in [FILE_TOOLS.md](../FILE_TOOLS.md).
- **Related roadmap:** C2 file tools only.

## Context and decision

Existing truncate/write syscalls can acknowledge a truncated destination before
a copy or edit is complete. Existing file handles name paths rather than inodes.
The host-tested copy, rename and ASCII line editor need an application adapter
that preserves storage failure outcomes and process directory authority.

Add optional ABI 19 feature bit 8 and syscall 62 for bounded copy, file
move/replace and one-shot line edits. Copy both complete argument ranges before
parking the caller. Reject nonprintable bytes rather than sanitizing authority
or edited data. Preserve the kernel-owned directory scope and original path
spelling in the exact deferred request; resolve every component against the VFS
before mutation. All destinations and move sources must be under `/USER`.

The single coordinator stages at most one 512-byte file and commits once through
the existing scoped rollback and GFS2 acknowledgement/quarantine adapter. Copy
requires at most 17 bounded reads. No temporary VFS entry or file handle is
allocated. Every process can retain one fixed-size command request while parked.
Death before dispatch invalidates its owner/request identity. After dispatch the
bounded operation completes before another process is scheduled; it cannot be
undone by a late cancellation.

Move replaces files without allocating another node. After an acknowledged
move, revoke every file capability naming source or destination, including
case-only aliases. Failed commits keep both handles and the acknowledged RAM
view. Copy/edit keep live path capabilities and their offsets, as existing
writes do. A one-shot edit reads and saves in the same dispatch, with no
retained editor conflict window.

## Alternatives and limits

Copying through truncate/write exposes intermediate acknowledged files.
Temporary-file publication needs extra namespace capacity and an application
rename API plus staging cleanup. An inode/descriptor identity model is broader
than this bounded file-tool gate. Those alternatives are not prerequisites for
512-byte single-dispatch commands.

Directory moves, larger files, interactive retained editing sessions and raw
network diagnostics require separate contracts. [ADR-0020](0020-bounded-console-network-diagnostics.md)
now defines implemented bounded DNS tooling and an owned ICMP echo interface,
with local execution evidence in FILE_TOOLS.md. The constant-reply ABI test
remains separate from ICMP echo.

## Compatibility, rollback and verification

No on-disk format or existing syscall changes. The shell negotiates the optional
feature before using it; rebuild kernel/runtime/shell together. Rollback removes
the feature and command dispatch; saved files remain ordinary GFS2 files.

Host tests cover real VFS/stream readers, invalid traversal/text, EOF, short I/O,
quota exhaustion and reuse. The storage fault corpus covers acknowledged saves,
failed writes/flushes, torn writes, rollback/quarantine and old-or-new remount.
The guest manager probe and normal debug/release command transcript add request
identity, handle revocation, process cleanup and actual shell dispatch evidence.
Exact executed commits and remaining criteria are recorded in FILE_TOOLS.md.
