/* Host unit tests for the Step 2 verified backup (flash_bk.c, fw v1.3.70, #31):
 *   sh fw/tests/run_host_tests.sh
 * A model flash stands in for the chip: healthy sectors, a one-off read glitch, cells that
 * flicker between reads (froggy666uk), a cell that changed between the check pass and the
 * download, a failing read and a read mode that garbles everything. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../flash_bk.c"

static int g_fail;
#define CHECK(cond, what) do { if (!(cond)) { printf("FAIL %s:%d %s\n", __FILE__, __LINE__, what); g_fail = 1; } } while (0)

void *sdram_alloc(size_t bytes) { return calloc(1, bytes); }

#define FLASH_SIZE (64u * 1024u) /* 16 sectors */
static uint8_t g_flash[FLASH_SIZE];
static uint32_t g_reads, g_now_us;
/* Glitches and weak cells */
static int g_glitch_on_read = -1;       /* flips bit 2 of byte 100 of sector 3 on that read number */
static uint32_t g_flicker_off = 0xFFFFFFFFu; /* this byte's bit 3 reads 1 on every 3rd read touching it */
static uint32_t g_flicker_hits;
static uint32_t g_drift_off = 0xFFFFFFFFu;   /* this byte's bit 5 reads 1 until the clock passes g_drift_us */
static uint32_t g_drift_us;
static int g_fail_read = -1;            /* that read number fails */
static int g_garble;                    /* every read XORs a read-number pattern into everything */

static int model_read(uint32_t off, uint8_t *dst, uint32_t len, uint8_t alt) {
    (void)alt;
    int n = (int)g_reads++;
    g_now_us += 50u;
    if (n == g_fail_read) return 0;
    if (off + len > FLASH_SIZE) return 0;
    memcpy(dst, g_flash + off, len);
    if (n == g_glitch_on_read && off <= 3u * 4096u + 100u && off + len > 3u * 4096u + 100u) {
        dst[3u * 4096u + 100u - off] ^= 0x04u;
    }
    if (g_flicker_off >= off && g_flicker_off < off + len && (++g_flicker_hits % 3u) == 0u) {
        dst[g_flicker_off - off] |= 0x08u;
    }
    if (g_drift_off >= off && g_drift_off < off + len && g_now_us < g_drift_us) {
        dst[g_drift_off - off] |= 0x20u;
    }
    if (g_garble) {
        for (uint32_t i = 0; i < len; i++) dst[i] ^= (uint8_t)((n * 37 + (int)i) & 0x11);
    }
    return 1;
}
static void model_pause(uint32_t us) { g_now_us += us; }
static uint32_t crc32(const uint8_t *d, uint32_t n) {
    uint32_t c = 0xFFFFFFFFu;
    for (uint32_t i = 0; i < n; i++) {
        c ^= d[i];
        for (int k = 0; k < 8; k++) c = (c >> 1) ^ (0xEDB88320u & (0u - (c & 1u)));
    }
    return ~c;
}
static const flash_bk_io_t k_io = { model_read, model_pause, crc32 };

static void reset_model(void) {
    for (uint32_t i = 0; i < FLASH_SIZE; i++) g_flash[i] = (uint8_t)((i * 2654435761u) >> 13);
    memset(g_flash + 8u * 4096u, 0xFF, 4096u); /* an erased sector */
    g_flash[3u * 4096u + 100u] &= (uint8_t)~0x04u;
    g_reads = 0; g_now_us = 0;
    g_glitch_on_read = -1; g_flicker_off = 0xFFFFFFFFu; g_flicker_hits = 0;
    g_drift_off = 0xFFFFFFFFu; g_drift_us = 0; g_fail_read = -1; g_garble = 0;
}

/* Runs a whole backup: the check pass, then every sector. Returns the sectors' combined status
 * (first non-OK) and copies the image out. */
static int backup(uint8_t *img, uint32_t *weak_total) {
    if (!flash_bk_check_pass(&k_io, FLASH_SIZE, NULL)) return -1;
    g_now_us += 5000000u; /* the download comes seconds later */
    *weak_total = 0;
    for (uint32_t s = 0; s < FLASH_SIZE / 4096u; s++) {
        int st = flash_bk_load_sector(&k_io, FLASH_SIZE, s);
        if (st != FLASH_BK_OK) return st;
        memcpy(img + s * 4096u, flash_bk_sector(), 4096u);
        const flash_bk_weak_t *w;
        *weak_total += flash_bk_weak(&w);
    }
    return FLASH_BK_OK;
}

int main(void) {
    static uint8_t img[FLASH_SIZE];
    uint32_t weak;
    CHECK(flash_bk_alloc(), "buffers");
    CHECK(flash_bk_ready(FLASH_SIZE) && !flash_bk_ready(17u * 1024u * 1024u), "16 MB fits, 17 MB doesn't");

    /* A healthy chip: three reads per byte (check pass + two), the exact image, nothing reported. */
    reset_model();
    CHECK(backup(img, &weak) == FLASH_BK_OK, "healthy: ok");
    CHECK(memcmp(img, g_flash, FLASH_SIZE) == 0, "healthy: exact image");
    CHECK(weak == 0, "healthy: nothing reported");
    CHECK(g_reads == 3u * 16u, "healthy: 3 reads per sector, no votes");

    /* A loaded sector asked for again (a chunk the USB lost) is served without reading again. */
    uint32_t before = g_reads;
    CHECK(flash_bk_load_sector(&k_io, FLASH_SIZE, 15u) == FLASH_BK_OK && g_reads == before, "cached sector");

    /* A one-off glitch in the second read: the vote re-reads, every vote agrees, the image is
     * exact, and since the check pass agrees too nothing is reported. */
    reset_model();
    g_glitch_on_read = 16 + 3 * 2 + 1; /* sector 3's second download read */
    CHECK(backup(img, &weak) == FLASH_BK_OK, "glitch: ok");
    CHECK(memcmp(img, g_flash, FLASH_SIZE) == 0, "glitch: exact image");
    CHECK(weak == 0, "glitch: nothing to report");

    /* A flickering cell (reads 1 on one read in three, true value 0): voted back to 0 and
     * reported with its count of ones. */
    reset_model();
    g_flicker_off = 5u * 4096u + 777u;
    g_flash[g_flicker_off] &= (uint8_t)~0x08u;
    CHECK(backup(img, &weak) == FLASH_BK_OK, "flicker: ok");
    CHECK(memcmp(img, g_flash, FLASH_SIZE) == 0, "flicker: the majority value");
    CHECK(weak == 1, "flicker: one bit reported");
    {
        flash_bk_load_sector(&k_io, FLASH_SIZE, 5u);
        const flash_bk_weak_t *w;
        uint32_t n = flash_bk_weak(&w);
        CHECK(n == 1 && w[0].idx == 777u && w[0].bit == 3u && w[0].ones > 0 && w[0].ones < FLASH_BK_VOTES / 2u + 1u,
              "flicker: where, which bit, how many ones");
    }

    /* A cell that read 1 during the check pass and 0 ever since: every vote agrees, yet not with
     * the check pass. Reported for the whole sector. */
    reset_model();
    g_drift_off = 6u * 4096u + 10u;
    g_flash[g_drift_off] &= (uint8_t)~0x20u;
    g_drift_us = 2000000u; /* the check pass is over by then, the download starts later */
    CHECK(backup(img, &weak) == FLASH_BK_OK, "drift: ok");
    CHECK(weak == 1, "drift: reported");
    {
        flash_bk_load_sector(&k_io, FLASH_SIZE, 6u);
        const flash_bk_weak_t *w;
        CHECK(flash_bk_weak(&w) == 1 && w[0].bit == FLASH_BK_SECTOR_DIFFERED, "drift: as a whole sector");
    }

    /* A read that fails stops the sector. */
    reset_model();
    g_fail_read = 16 + 4;
    CHECK(backup(img, &weak) == FLASH_BK_READ_FAIL, "read failure");

    /* A read mode that garbles everything is not weak cells: unreadable, not a vote. */
    reset_model();
    CHECK(flash_bk_check_pass(&k_io, FLASH_SIZE, NULL), "garble: check pass");
    g_garble = 1;
    CHECK(flash_bk_load_sector(&k_io, FLASH_SIZE, 2u) == FLASH_BK_UNSTABLE, "garble: unreadable");

    /* The erased sector is all 0xFF (sent as one byte by the firmware). */
    reset_model();
    CHECK(backup(img, &weak) == FLASH_BK_OK && img[8u * 4096u] == 0xFF && img[8u * 4096u + 4095u] == 0xFF, "erased sector");

    printf(g_fail ? "test_flash_bk: FAILED\n" : "test_flash_bk: all passed\n");
    return g_fail;
}
