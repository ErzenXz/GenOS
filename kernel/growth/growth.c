/* GenOS static-cache boundary for pinned littlefs. See PROVENANCE.md. */
#include "growth.h"
#include "lfs.h"
#define GFS_FILES 16
#define GFS_FILE_MAX (1024u * 1024u)
struct gfs_state {
    lfs_t fs;
    struct lfs_config config;
    lfs_file_t files[GFS_FILES];
    struct lfs_file_config file_config[GFS_FILES];
    uint8_t file_cache[GFS_FILES][512];
    uint8_t read_cache[512], prog_cache[512], lookahead[128];
    bool open[GFS_FILES], mounted;
    void *context;
    gfs_read_cb read;
    gfs_prog_cb prog;
    gfs_erase_cb erase;
    gfs_sync_cb sync;
    /* Mount-only traversal scratch: fixed memory, no recursive C stack. */
    lfs_dir_t scan_dirs[33];
    uint16_t scan_lengths[33];
    char scan_path[256];
};
_Static_assert(sizeof(struct gfs_state) <= 32768, "provider exceeds storage budget");
_Static_assert(_Alignof(struct gfs_state) <= 16, "provider alignment exceeds storage");
static int cb_read(const struct lfs_config *c, lfs_block_t b, lfs_off_t o, void *p, lfs_size_t n) {
    struct gfs_state *s = c->context;
    return s->context && s->read ? s->read(s->context, b, o, p, n) : LFS_ERR_IO;
}
static int cb_prog(const struct lfs_config *c, lfs_block_t b, lfs_off_t o, const void *p, lfs_size_t n) {
    struct gfs_state *s = c->context;
    return s->context && s->prog ? s->prog(s->context, b, o, p, n) : LFS_ERR_IO;
}
static int cb_erase(const struct lfs_config *c, lfs_block_t b) {
    struct gfs_state *s = c->context;
    return s->context && s->erase ? s->erase(s->context, b) : LFS_ERR_IO;
}
static int cb_sync(const struct lfs_config *c) {
    struct gfs_state *s = c->context;
    return s->context && s->sync ? s->sync(s->context) : LFS_ERR_IO;
}
static int finish(struct gfs_state *s, int result) { (void)s; return result; }
static bool valid_path(const char *p) {
    if (!p || !*p) return false;
    for (uint32_t i = 0; i <= 255; ++i) if (!p[i]) return true;
    return false;
}
static bool valid_slot(struct gfs_state *s, uint32_t slot) {
    return s->mounted && slot < GFS_FILES && s->open[slot];
}
size_t gfs_size(void) { return sizeof(struct gfs_state); }
size_t gfs_alignment(void) { return _Alignof(struct gfs_state); }
int gfs_init(void *state, uint32_t block_count) {
    if (!state || (uintptr_t)state % _Alignof(struct gfs_state) || block_count < 2 || block_count > 16384) return LFS_ERR_INVAL;
    struct gfs_state *s = state;
    memset(s, 0, sizeof(*s));
    s->config = (struct lfs_config){
        .context = s, .read = cb_read, .prog = cb_prog, .erase = cb_erase, .sync = cb_sync,
        .read_size = 512, .prog_size = 512, .block_size = 4096, .block_count = block_count,
        .block_cycles = -1, .cache_size = 512, .lookahead_size = 128,
        .read_buffer = s->read_cache, .prog_buffer = s->prog_cache, .lookahead_buffer = s->lookahead,
        .name_max = 255, .file_max = GFS_FILE_MAX, .metadata_max = 4096, .inline_max = 128,
    };
    for (uint32_t i = 0; i < GFS_FILES; ++i) s->file_config[i].buffer = s->file_cache[i];
    return 0;
}
void gfs_bind(void *state, void *context, gfs_read_cb read, gfs_prog_cb prog,
        gfs_erase_cb erase, gfs_sync_cb sync) {
    struct gfs_state *s = state;
    s->context = context; s->read = read; s->prog = prog; s->erase = erase; s->sync = sync;
}
int gfs_format(void *state) {
    struct gfs_state *s = state;
    return finish(s, s->mounted ? LFS_ERR_INVAL : lfs_format(&s->fs, &s->config));
}
int gfs_mount(void *state) {
    struct gfs_state *s = state;
    if (s->mounted) return finish(s, LFS_ERR_INVAL);
    int result = lfs_mount(&s->fs, &s->config);
    s->mounted = result == 0;
    return finish(s, result);
}
int gfs_usage(void *state, uint32_t entry_limit, uint32_t byte_limit,
        uint32_t *entries, uint32_t *bytes) {
    struct gfs_state *s = state;
    if (!s->mounted || !entries || !bytes || !entry_limit || entry_limit > 1024
            || byte_limit > 32u*1024u*1024u) return LFS_ERR_INVAL;
    uint32_t count = 0, total = 0, opened = 0;
    s->scan_path[0] = '/'; s->scan_path[1] = 0;
    s->scan_lengths[0] = 1;
    int result = lfs_dir_open(&s->fs, &s->scan_dirs[0], s->scan_path);
    if (result) return result;
    opened = 1;
    while (opened) {
        struct lfs_info info;
        result = lfs_dir_read(&s->fs, &s->scan_dirs[opened-1], &info);
        if (result < 0) break;
        if (!result) {
            result = lfs_dir_close(&s->fs, &s->scan_dirs[--opened]);
            if (result) break;
            continue;
        }
        if (info.name[0] == '.' && (!info.name[1] || (info.name[1] == '.' && !info.name[2]))) continue;
        if (++count > entry_limit) { result = LFS_ERR_NOSPC; break; }
        uint32_t length = s->scan_lengths[opened-1];
        if (length > 1) s->scan_path[length++] = '/';
        uint32_t name_length = 0;
        while (name_length < sizeof(info.name) && info.name[name_length]) {
            char c = info.name[name_length++];
            if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
                    || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-')
                    || length >= 255) { result = LFS_ERR_CORRUPT; goto done; }
            s->scan_path[length++] = c;
        }
        if (!name_length || name_length == sizeof(info.name) || opened > 32) {
            result = LFS_ERR_CORRUPT; break;
        }
        s->scan_path[length] = 0;
        if (info.type == LFS_TYPE_REG) {
            if (info.size > GFS_FILE_MAX || info.size > byte_limit - total) {
                result = LFS_ERR_NOSPC; break;
            }
            total += info.size;
        } else if (info.type == LFS_TYPE_DIR) {
            result = lfs_dir_open(&s->fs, &s->scan_dirs[opened], s->scan_path);
            if (result) break;
            s->scan_lengths[opened++] = (uint16_t)length;
        } else { result = LFS_ERR_CORRUPT; break; }
    }
done:
    while (opened) {
        int closed = lfs_dir_close(&s->fs, &s->scan_dirs[--opened]);
        if (result >= 0 && closed < 0) result = closed;
    }
    if (result < 0) return result;
    *entries = count; *bytes = total;
    return 0;
}
int gfs_dispose_file(void *state, uint32_t slot) {
    struct gfs_state *s = state;
    if (!valid_slot(s, slot)) return finish(s, LFS_ERR_BADF);
    /* Pinned lfs_file_close_ checks ERRED before sync, then only unlinks and
     * frees a cache if cfg->buffer is NULL. Our cache is always owned/static.
     * Thus disposal cannot invoke any device callback, even for dirty files. */
    s->files[slot].flags |= LFS_F_ERRED;
    int result = lfs_file_close(&s->fs, &s->files[slot]);
    s->open[slot] = false;
    return finish(s, result);
}
int gfs_unmount(void *state) {
    struct gfs_state *s = state;
    if (!s->mounted) return finish(s, LFS_ERR_INVAL);
    for (uint32_t i = 0; i < GFS_FILES; ++i) if (s->open[i]) (void)gfs_dispose_file(s, i);
    int result = lfs_unmount(&s->fs);
    s->mounted = false;
    return finish(s, result);
}
int gfs_open(void *state, uint32_t slot, const char *path, uint32_t flags) {
    struct gfs_state *s = state;
    if (!s->mounted || slot >= GFS_FILES || s->open[slot] || !valid_path(path)
            || (flags & ~(3u | LFS_O_CREAT | LFS_O_EXCL | LFS_O_TRUNC)) || !(flags & 3u)) return finish(s, LFS_ERR_INVAL);
    int result = lfs_file_opencfg(&s->fs, &s->files[slot], path, (int)flags, &s->file_config[slot]);
    if (!result) s->open[slot] = true;
    return finish(s, result);
}
int32_t gfs_read_at(void *state, uint32_t slot, uint32_t offset, void *buffer, uint32_t len) {
    struct gfs_state *s = state;
    if (!valid_slot(s, slot)) return finish(s, LFS_ERR_BADF);
    if ((s->files[slot].flags & 3u) == LFS_O_WRONLY) return finish(s, LFS_ERR_BADF);
    if (offset > GFS_FILE_MAX || len > 4096 || (!buffer && len)) return finish(s, LFS_ERR_INVAL);
    lfs_soff_t pos = lfs_file_seek(&s->fs, &s->files[slot], (lfs_soff_t)offset, LFS_SEEK_SET);
    return finish(s, pos < 0 ? pos : lfs_file_read(&s->fs, &s->files[slot], buffer, len));
}
int32_t gfs_write_at(void *state, uint32_t slot, uint32_t offset, const void *buffer, uint32_t len) {
    struct gfs_state *s = state;
    if (!valid_slot(s, slot)) return finish(s, LFS_ERR_BADF);
    if ((s->files[slot].flags & 3u) == LFS_O_RDONLY) return finish(s, LFS_ERR_BADF);
    if (offset > GFS_FILE_MAX || len > 4096 || len > GFS_FILE_MAX - offset || (!buffer && len)) return finish(s, LFS_ERR_INVAL);
    lfs_soff_t pos = lfs_file_seek(&s->fs, &s->files[slot], (lfs_soff_t)offset, LFS_SEEK_SET);
    return finish(s, pos < 0 ? pos : lfs_file_write(&s->fs, &s->files[slot], buffer, len));
}
int gfs_sync_file(void *state, uint32_t slot) {
    struct gfs_state *s = state;
    return finish(s, valid_slot(s, slot) ? lfs_file_sync(&s->fs, &s->files[slot]) : LFS_ERR_BADF);
}
int gfs_remove(void *state, const char *path) {
    struct gfs_state *s = state;
    return finish(s, s->mounted && valid_path(path) ? lfs_remove(&s->fs, path) : LFS_ERR_INVAL);
}
int gfs_mkdir(void *state, const char *path) {
    struct gfs_state *s = state;
    return finish(s, s->mounted && valid_path(path) ? lfs_mkdir(&s->fs, path) : LFS_ERR_INVAL);
}
int gfs_stat(void *state, const char *path, uint32_t *type, uint32_t *size) {
    struct gfs_state *s = state; struct lfs_info info;
    gfs_memset(&info, 0, sizeof(info));
    if (!s->mounted || !valid_path(path) || !type || !size) return finish(s, LFS_ERR_INVAL);
    int result = lfs_stat(&s->fs, path, &info);
    if (!result) { *type = info.type; *size = info.size; }
    return finish(s, result);
}
int gfs_dir_at(void *state, const char *path, uint32_t cursor, char name[256], uint32_t *type, uint32_t *size) {
    struct gfs_state *s = state; lfs_dir_t dir; struct lfs_info info;
    gfs_memset(&info, 0, sizeof(info));
    if (!s->mounted || !valid_path(path) || cursor > 1024 || !name || !type || !size) return finish(s, LFS_ERR_INVAL);
    int result = lfs_dir_open(&s->fs, &dir, path);
    if (result) return finish(s, result);
    uint32_t seen = 0;
    while ((result = lfs_dir_read(&s->fs, &dir, &info)) > 0) {
        if (info.name[0] == '.' && (!info.name[1] || (info.name[1] == '.' && !info.name[2]))) continue;
        if (seen++ == cursor) { memcpy(name, info.name, sizeof(info.name)); *type = info.type; *size = info.size; break; }
    }
    int closed = lfs_dir_close(&s->fs, &dir);
    return finish(s, result < 0 ? result : closed < 0 ? closed : result);
}
