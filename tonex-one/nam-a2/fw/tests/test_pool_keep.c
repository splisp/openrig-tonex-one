/* Host unit tests for pool_keep.h (v1.3.72): saving the preset pool keeps the saved bytes of a
 * preset with unsaved edits, the parts of a range that cross a sector edge included. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../pool_keep.h"

static int g_failed;
#define CHECK(cond) do { if (!(cond)) { printf("  FAIL %s:%d  %s\n", __FILE__, __LINE__, #cond); g_failed = 1; } } while (0)

#define POOL 16384u
#define SEC 4096u
static uint8_t g_flash[POOL]; /* what Save wrote last time */
static uint8_t g_ram[POOL];   /* the pool now, unsaved edits included */
static int g_fail_reads;

static int read_flash(uint32_t off, uint8_t *dst, uint32_t len) {
    if (g_fail_reads) return 0;
    if (off + len > POOL) return 0;
    memcpy(dst, g_flash + off, len);
    return 1;
}

/* Saves the whole pool the way persist_save_to_flash does, into `out`. */
static void save(uint8_t *out, const pool_range_t *r, int n) {
    uint8_t buf[SEC];
    for (uint32_t off = 0; off < POOL; off += SEC) {
        memcpy(buf, g_ram + off, SEC);
        int t = pool_keep_patch(buf, off, SEC, r, n, read_flash);
        memcpy(out + off, (t > 0) ? buf : g_ram + off, SEC);
    }
}

int main(void) {
    memset(g_flash, 0x11, POOL);
    memset(g_ram, 0x11, POOL);
    /* A draft capture over a sector edge (3000..10500), a draft record in sector 0, and an edit
     * to another preset (saved) at 12000. */
    memset(g_ram + 3000, 0xAA, 7500);
    memset(g_ram + 100, 0xBB, 40);
    memset(g_ram + 12000, 0xCC, 64);
    pool_range_t keep[] = { { 3000u, 7500u }, { 100u, 40u }, { 0u, 0u } };

    uint8_t out[POOL];
    save(out, keep, 3);
    int draft_kept = 1;
    for (uint32_t i = 3000; i < 10500; i++) draft_kept &= (out[i] == 0x11);
    for (uint32_t i = 100; i < 140; i++) draft_kept &= (out[i] == 0x11);
    CHECK(draft_kept);                  /* the unsaved capture and record never reach flash */
    CHECK(out[12000] == 0xCC);          /* the other preset's change is saved */
    CHECK(out[2999] == 0x11 && out[10500] == 0x11);

    /* No ranges: the RAM pool goes to flash as is. */
    save(out, keep, 0);
    CHECK(out[5000] == 0xAA && out[120] == 0xBB);

    /* A failed read: the sector is written from RAM, as before v1.3.72. */
    uint8_t buf[SEC];
    memcpy(buf, g_ram, SEC);
    g_fail_reads = 1;
    CHECK(pool_keep_patch(buf, 0u, SEC, keep, 3, read_flash) == -1);
    g_fail_reads = 0;

    /* A range outside the sector touches nothing. */
    memcpy(buf, g_ram + 3u * SEC, SEC);
    CHECK(pool_keep_patch(buf, 3u * SEC, SEC, keep, 3, read_flash) == 0);
    CHECK(memcmp(buf, g_ram + 3u * SEC, SEC) == 0);

    if (g_failed) { printf("test_pool_keep: FAILED\n"); return 1; }
    printf("test_pool_keep: OK\n");
    return 0;
}
