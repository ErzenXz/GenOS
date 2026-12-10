/* Host-only boundary regression; never linked into the kernel. */
#include "growth.h"
#include <assert.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
struct disk { unsigned char *bytes; unsigned calls; };
static int rd(void *p, uint32_t b, uint32_t o, void *out, uint32_t n) {
    struct disk *d = p; ++d->calls; assert(b < 16384 && o+n <= 4096);
    memcpy(out, d->bytes + (size_t)b*4096 + o, n); return 0;
}
static int wr(void *p, uint32_t b, uint32_t o, const void *in, uint32_t n) {
    struct disk *d = p; ++d->calls; assert(b < 16384 && o+n <= 4096);
    memcpy(d->bytes + (size_t)b*4096 + o, in, n); return 0;
}
static int er(void *p, uint32_t b) {
    struct disk *d = p; ++d->calls; assert(b < 16384);
    memset(d->bytes + (size_t)b*4096, 255, 4096); return 0;
}
static int sy(void *p) { ++((struct disk *)p)->calls; return 0; }
#define BIND() gfs_bind(s, &d, rd, wr, er, sy)
#define UNBIND() gfs_bind(s, NULL, rd, wr, er, sy)
int main(void) {
    struct disk d = {malloc(64u*1024u*1024u), 0}; assert(d.bytes);
    memset(d.bytes, 255, 64u*1024u*1024u);
    void *s = aligned_alloc(16, (gfs_size()+15)&~(size_t)15); assert(s);
    assert(gfs_size() <= 32768 && gfs_alignment() <= 16);
    assert(gfs_init(s, 16385) < 0); assert(gfs_init(s, 1) < 0);
    assert(!gfs_init(s, 16384));
    BIND(); assert(!gfs_format(s)); BIND(); assert(!gfs_mount(s));
    BIND(); assert(!gfs_open(s, 0, "/large", 0x303));
    assert(!gfs_sync_file(s, 0)); UNBIND();
    unsigned char data[4096], out[4096];
    for (unsigned block = 0; block < 256; ++block) {
        for (unsigned i = 0; i < sizeof data; ++i) data[i] = (unsigned char)(block+i);
        BIND(); assert(gfs_write_at(s, 0, block*4096, data, sizeof data) == sizeof data);
    }
    assert(!gfs_sync_file(s, 0)); UNBIND();
    unsigned count = d.calls; assert(!gfs_dispose_file(s, 0)); assert(count == d.calls);
    BIND(); assert(!gfs_unmount(s)); BIND(); assert(!gfs_mount(s));
    BIND(); assert(!gfs_open(s, 0, "/large", 1));
    for (unsigned block = 0; block < 256; ++block) {
        BIND(); assert(gfs_read_at(s, 0, block*4096, out, sizeof out) == sizeof out);
        for (unsigned i = 0; i < sizeof out; ++i) assert(out[i] == (unsigned char)(block+i));
    }
    BIND(); assert(!gfs_open(s, 1, "/discard", 0x103));
    BIND(); assert(gfs_write_at(s, 1, 0, "dirty", 5) == 5); UNBIND();
    count = d.calls; assert(!gfs_dispose_file(s, 1)); assert(d.calls == count);
    BIND(); assert(gfs_open(s, 1, "/large", 0x303) == -17); UNBIND();
    BIND(); assert(!gfs_open(s, 1, "/discard", 1));
    BIND(); assert(gfs_read_at(s, 1, 0, out, sizeof out) == 0); UNBIND();
    count = d.calls; assert(gfs_read_at(s, 1, 0, out, 4097) < 0);
    assert(gfs_write_at(s, 0, 0, out, 4097) < 0); assert(d.calls == count);
    for (unsigned i = 2; i < 16; ++i) { BIND(); assert(!gfs_open(s, i, "/large", 1)); }
    count = d.calls; BIND(); assert(gfs_open(s, 16, "/never", 0x103) < 0); assert(d.calls == count);
    BIND(); assert(gfs_stat(s, "/never", &(uint32_t){0}, &(uint32_t){0}) < 0);
    for (unsigned i = 0; i < 16; ++i) assert(!gfs_dispose_file(s, i));
    uint32_t entries = 99, bytes = 99;
    BIND(); assert(!gfs_usage(s, 1024, 32u*1024u*1024u, &entries, &bytes));
    assert(entries == 2 && bytes == 1024u*1024u);
    entries = 99; bytes = 99;
    assert(gfs_usage(s, 1, 32u*1024u*1024u, &entries, &bytes) == -28);
    assert(entries == 99 && bytes == 99);
    assert(gfs_usage(s, 1024, 1024u*1024u-1, &entries, &bytes) == -28);
    assert(entries == 99 && bytes == 99);
    char path[256] = "";
    for (unsigned i = 0; i < 32; ++i) {
        strcat(path, "/d"); assert(!gfs_mkdir(s, path));
    }
    assert(!gfs_usage(s, 1024, 32u*1024u*1024u, &entries, &bytes));
    assert(entries == 34);
    strcat(path, "/d"); assert(!gfs_mkdir(s, path));
    assert(gfs_usage(s, 1024, 32u*1024u*1024u, &entries, &bytes) == -84);
    assert(!gfs_remove(s, path));
    while (strlen(path)) {
        path[strlen(path)-2] = 0;
        if (strlen(path)) assert(!gfs_remove(s, path));
    }
    assert(!gfs_mkdir(s, "/bad name"));
    assert(gfs_usage(s, 1024, 32u*1024u*1024u, &entries, &bytes) == -84);
    assert(!gfs_remove(s, "/bad name"));
    assert(!gfs_mkdir(s, "/nested"));
    strcpy(path, "/nested/"); memset(path+8, 'a', 247); path[255] = 0;
    assert(!gfs_mkdir(s, path));
    assert(!gfs_usage(s, 1024, 32u*1024u*1024u, &entries, &bytes));
    // A 255-byte directory plus a child exceeds the complete-path policy.
    char child[258]; memcpy(child, path, 255); memcpy(child+255, "/x", 3);
    count = d.calls;
    assert(gfs_open(s, 0, child, 0x303) == -22);
    assert(d.calls == count);
    assert(!gfs_remove(s, path));
    // The raw shim also accepts root-relative strings. A 254-byte absolute
    // parent plus /x is 256 bytes; its relative spelling fits the shim's 255
    // byte bound. Seed that externally created namespace, then reject recount.
    path[254] = 0; assert(!gfs_mkdir(s, path));
    memcpy(child, path, 254); memcpy(child+254, "/x", 3);
    assert(!gfs_mkdir(s, child+1));
    assert(gfs_usage(s, 1024, 32u*1024u*1024u, &entries, &bytes) == -84);
    assert(!gfs_remove(s, child+1)); assert(!gfs_remove(s, path));
    assert(!gfs_remove(s, "/nested"));
    for (unsigned i = 0; i < 1023; ++i) {
        snprintf(path, sizeof(path), "/e%04u", i);
        assert(!gfs_open(s, 0, path, 0x303));
        assert(!gfs_sync_file(s, 0)); assert(!gfs_dispose_file(s, 0));
    }
    // Raw shim calls intentionally bypass Rust admission to model oversized media.
    assert(gfs_usage(s, 1024, 32u*1024u*1024u, &entries, &bytes) == -28);
    assert(!gfs_remove(s, "/e1022"));
    assert(!gfs_usage(s, 1024, 32u*1024u*1024u, &entries, &bytes));
    assert(entries == 1024 && bytes == 1024u*1024u);
    UNBIND(); count = d.calls; assert(!gfs_unmount(s)); assert(d.calls == count);
    free(s); free(d.bytes); return 0;
}
