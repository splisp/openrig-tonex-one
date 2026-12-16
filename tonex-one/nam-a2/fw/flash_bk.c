/* Step 2 stock backup, verified sector by sector (#31, fw v1.3.70): see flash_bk.h.
 * All SDRAM: functions COLD_TEXT, buffers from sdram_alloc. */
#include "flash_bk.h"
#include "sdram.h"
#include <stddef.h>

extern void *memset(void *d, int c, size_t n);
extern int   memcmp(const void *a, const void *b, size_t n);

static uint32_t        *g_crc;   /* one CRC-32 per sector from the check pass */
static uint8_t         *g_sec;   /* the loaded sector */
static uint8_t         *g_alt;   /* its second read, then each vote read */
static uint8_t         *g_votes; /* 512 x 8 per-bit counters of ones (also the caller's scratch) */
static flash_bk_weak_t *g_weak;  /* FLASH_BK_WEAK_MAX */
static uint32_t         g_nweak;
static uint32_t         g_idx = 0xFFFFFFFFu; /* sector in g_sec */
static int              g_status;

COLD_TEXT int flash_bk_alloc(void) {
    if (!g_crc)   g_crc   = (uint32_t *)sdram_alloc(FLASH_BK_MAX_SECTORS * 4u);
    if (!g_sec)   g_sec   = (uint8_t *)sdram_alloc(FLASH_BK_SECTOR);
    if (!g_alt)   g_alt   = (uint8_t *)sdram_alloc(FLASH_BK_SECTOR);
    if (!g_votes) g_votes = (uint8_t *)sdram_alloc(FLASH_BK_SCRATCH);
    if (!g_weak)  g_weak  = (flash_bk_weak_t *)sdram_alloc(FLASH_BK_WEAK_MAX * sizeof(flash_bk_weak_t));
    return (g_crc && g_sec && g_alt && g_votes && g_weak) ? 1 : 0;
}

COLD_TEXT int flash_bk_ready(uint32_t flash_size) {
    return (g_crc && g_sec && g_alt && g_votes && g_weak && flash_size > 0u &&
            (flash_size + FLASH_BK_SECTOR - 1u) / FLASH_BK_SECTOR <= FLASH_BK_MAX_SECTORS) ? 1 : 0;
}

COLD_TEXT static uint32_t sector_len(uint32_t flash_size, uint32_t sec) {
    uint32_t off = sec * FLASH_BK_SECTOR;
    if (off >= flash_size) return 0u;
    uint32_t n = flash_size - off;
    return n > FLASH_BK_SECTOR ? FLASH_BK_SECTOR : n;
}

COLD_TEXT int flash_bk_check_pass(const flash_bk_io_t *io, uint32_t flash_size, void (*tick)(void)) {
    g_idx = 0xFFFFFFFFu;
    if (!flash_bk_ready(flash_size)) return 0;
    uint32_t sectors = (flash_size + FLASH_BK_SECTOR - 1u) / FLASH_BK_SECTOR;
    for (uint32_t s = 0; s < sectors; s++) {
        uint32_t n = sector_len(flash_size, s);
        if (!io->read(s * FLASH_BK_SECTOR, g_alt, n, 0u)) return 0;
        g_crc[s] = io->crc32(g_alt, n);
        if (tick) tick();
    }
    return 1;
}

COLD_TEXT static void add_votes(const uint8_t *d, uint32_t len) {
    for (uint32_t i = 0; i < len; i++) {
        uint8_t v = d[i];
        if (!v) continue;
        uint8_t *c = g_votes + i * 8u;
        for (uint32_t b = 0; b < 8u; b++) c[b] = (uint8_t)(c[b] + ((v >> b) & 1u));
    }
}

/* Votes bytes [rel, rel + len) of the sector at `off` into g_sec. */
COLD_TEXT static int vote_chunk(const flash_bk_io_t *io, uint32_t off, uint32_t rel, uint32_t len) {
    memset(g_votes, 0, len * 8u);
    for (uint32_t r = 0; r < FLASH_BK_VOTES; r++) {
        if (r) io->pause_us(FLASH_BK_VOTE_GAP_US);
        if (!io->read(off + rel, g_alt, len, (uint8_t)(r & 1u))) return FLASH_BK_READ_FAIL;
        add_votes(g_alt, len);
    }
    uint32_t in_chunk = 0u;
    for (uint32_t i = 0; i < len; i++) {
        uint8_t v = 0u;
        const uint8_t *c = g_votes + i * 8u;
        for (uint32_t b = 0; b < 8u; b++) {
            if ((uint32_t)c[b] * 2u > FLASH_BK_VOTES) v |= (uint8_t)(1u << b);
            if (c[b] != 0u && c[b] != FLASH_BK_VOTES) {
                if (g_nweak >= FLASH_BK_WEAK_MAX || ++in_chunk > FLASH_BK_WEAK_CHUNK) return FLASH_BK_UNSTABLE;
                g_weak[g_nweak].idx = (uint16_t)(rel + i);
                g_weak[g_nweak].bit = (uint8_t)b;
                g_weak[g_nweak].ones = c[b];
                g_nweak++;
            }
        }
        g_sec[rel + i] = v;
    }
    return FLASH_BK_OK;
}

COLD_TEXT int flash_bk_load_sector(const flash_bk_io_t *io, uint32_t flash_size, uint32_t sec) {
    if (sec == g_idx) return g_status;
    g_idx = 0xFFFFFFFFu;
    g_nweak = 0u;
    uint32_t n = sector_len(flash_size, sec);
    if (!flash_bk_ready(flash_size) || n == 0u) return FLASH_BK_READ_FAIL;
    uint32_t off = sec * FLASH_BK_SECTOR;
    int st = FLASH_BK_OK;
    if (!io->read(off, g_sec, n, 0u) || !io->read(off, g_alt, n, 1u)) {
        st = FLASH_BK_READ_FAIL;
    } else if (memcmp(g_sec, g_alt, n) != 0 || io->crc32(g_sec, n) != g_crc[sec]) {
        for (uint32_t rel = 0; rel < n && st == FLASH_BK_OK; rel += FLASH_BK_CHUNK) {
            uint32_t len = n - rel;
            if (len > FLASH_BK_CHUNK) len = FLASH_BK_CHUNK;
            st = vote_chunk(io, off, rel, len);
        }
        if (st == FLASH_BK_OK && g_nweak == 0u && io->crc32(g_sec, n) != g_crc[sec]) {
            g_weak[0].idx = 0u;
            g_weak[0].bit = FLASH_BK_SECTOR_DIFFERED;
            g_weak[0].ones = 0u;
            g_nweak = 1u;
        }
    }
    g_status = st;
    g_idx = sec;
    return st;
}

COLD_TEXT const uint8_t *flash_bk_sector(void) {
    return g_sec;
}

COLD_TEXT uint32_t flash_bk_weak(const flash_bk_weak_t **out) {
    *out = g_weak;
    return g_nweak;
}

COLD_TEXT uint32_t flash_bk_check_crcs(const uint32_t **out, uint32_t flash_size) {
    *out = g_crc;
    return flash_bk_ready(flash_size) ? (flash_size + FLASH_BK_SECTOR - 1u) / FLASH_BK_SECTOR : 0u;
}

COLD_TEXT uint8_t *flash_bk_scratch(void) {
    return g_votes;
}
