#ifndef GENOS_GROWTH_H
#define GENOS_GROWTH_H
#include <stdint.h>
#include <stddef.h>
typedef int (*gfs_read_cb)(void *, uint32_t, uint32_t, void *, uint32_t);
typedef int (*gfs_prog_cb)(void *, uint32_t, uint32_t, const void *, uint32_t);
typedef int (*gfs_erase_cb)(void *, uint32_t);
typedef int (*gfs_sync_cb)(void *);
size_t gfs_size(void);
size_t gfs_alignment(void);
int gfs_init(void *state, uint32_t block_count);
/* Bind one synchronous exclusive operation scope. Several calls (such as
 * write_at + sync_file) may share that context. The caller MUST explicitly bind
 * context=NULL before releasing the borrowed context, including all error paths.
 * Operations never clear it automatically; callbacks refuse a null context.
 * State is pinned, initialized, and accessed exclusively throughout the scope.
 * gfs_init accepts 2..16384 blocks; file I/O accepts at most 4096 bytes per call.
 */
void gfs_bind(void *state, void *context, gfs_read_cb read, gfs_prog_cb prog,
        gfs_erase_cb erase, gfs_sync_cb sync);
int gfs_format(void *state);
int gfs_mount(void *state);
/* Read-only, bounded recount. Excludes root, includes directories and empty
 * files. Rejects paths/depths outside the GenOS policy and over-limit media.
 * All traversal objects are closed on success/error; no output on failure. */
int gfs_usage(void *state, uint32_t entry_limit, uint32_t byte_limit,
        uint32_t *entries, uint32_t *bytes);
int gfs_unmount(void *state);
int gfs_open(void *state, uint32_t slot, const char *path, uint32_t flags);
int32_t gfs_read_at(void *state, uint32_t slot, uint32_t offset, void *buffer, uint32_t len);
int32_t gfs_write_at(void *state, uint32_t slot, uint32_t offset, const void *buffer, uint32_t len);
int gfs_sync_file(void *state, uint32_t slot);
int gfs_dispose_file(void *state, uint32_t slot);
int gfs_remove(void *state, const char *path);
int gfs_mkdir(void *state, const char *path);
int gfs_stat(void *state, const char *path, uint32_t *type, uint32_t *size);
/* Returns 1 for entry, 0 at end, negative littlefs error. Excludes . and ... */
int gfs_dir_at(void *state, const char *path, uint32_t cursor, char name[256],
        uint32_t *type, uint32_t *size);
#endif
