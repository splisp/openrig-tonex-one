/* Dynamic EQ settings per block (fw v1.3.73, #79): see dyneq_store.h. All cold code, data in SDRAM. */
#include <stddef.h>
#include <string.h>

#include "dyneq_store.h"
#include "cold.h"
#include "qspi_ro.h"
#include "sdram.h"

#define DQS_MAGIC     0x31535144u /* "DQS1" */
#define DQS_SLOTS     16u
#define DQS_REC_BYTES (1u + DYNEQ_WIRE_LEN)
#define DQS_IMG_BYTES (DQS_FLASH_SECTORS * 4096u)

typedef struct {
    uint32_t magic;
    uint16_t used;  /* record bytes after the header */
    uint16_t count; /* records */
    uint32_t crc32; /* of `used` and the records */
} dqs_hdr_t;

/* Every record of every slot fits: the store can't overflow. */
typedef char dqs_fits_check[(sizeof(dqs_hdr_t) + DQS_SLOTS * DQS_BLOCKS * DQS_REC_BYTES <= DQS_IMG_BYTES) ? 1 : -1];

static dyneq_cfg_t *g_dqs_live; /* [DQS_BLOCKS]: what each block of the live preset plays */
static dyneq_cfg_t *g_dqs_slot; /* [DQS_SLOTS][DQS_BLOCKS]: DYNEQ_MAGIC = the block's own setting */
static uint8_t     *g_dqs_img;  /* flash image being written, DQS_IMG_BYTES */
static uint8_t     *g_dqs_old;  /* flash image read back, DQS_IMG_BYTES */

/* ---- wire format (shared with the SysEx handlers) ---- */

COLD_TEXT void dyneq_to_wire(const dyneq_cfg_t *c, uint8_t w[DYNEQ_WIRE_LEN]) {
    for (unsigned k = 0; k < DYNEQ_BANDS; k++) {
        const dyneq_band_t *b = &c->band[k];
        uint8_t *o = &w[k * 8u];
        o[0] = b->freq_cc & 0x7Fu;  o[1] = b->q_cc & 0x7Fu;
        o[2] = b->gain_cc & 0x7Fu;  o[3] = b->range_cc & 0x7Fu;
        o[4] = b->thr_cc & 0x7Fu;   o[5] = b->att_cc & 0x7Fu;
        o[6] = b->rel_cc & 0x7Fu;   o[7] = b->flags & 0x7Fu;
    }
}

COLD_TEXT void dyneq_from_wire(dyneq_cfg_t *c, const uint8_t w[DYNEQ_WIRE_LEN]) {
    c->magic = DYNEQ_MAGIC;
    c->reserved = 0u;
    for (unsigned k = 0; k < DYNEQ_BANDS; k++) {
        dyneq_band_t *b = &c->band[k];
        const uint8_t *q = &w[k * 8u];
        b->freq_cc = q[0] & 0x7Fu;  b->q_cc = q[1] & 0x7Fu;
        b->gain_cc = q[2] & 0x7Fu;  b->range_cc = q[3] & 0x7Fu;
        b->thr_cc = q[4] & 0x7Fu;   b->att_cc = q[5] & 0x7Fu;
        b->rel_cc = q[6] & 0x7Fu;   b->flags = q[7] & 0x7Fu;
    }
}

/* `c` as the engine keeps it: 7-bit bytes, the defaults for a config without DYNEQ_MAGIC. */
COLD_TEXT static void dqs_clean(dyneq_cfg_t *d, const dyneq_cfg_t *c) {
    if (!c || c->magic != DYNEQ_MAGIC) {
        dyneq_cfg_default(d);
        return;
    }
    uint8_t w[DYNEQ_WIRE_LEN];
    dyneq_to_wire(c, w);
    dyneq_from_wire(d, w);
}

COLD_TEXT static int dqs_same(const dyneq_cfg_t *a, const dyneq_cfg_t *b) {
    return memcmp(a->band, b->band, sizeof(a->band)) == 0;
}

COLD_TEXT static int dqs_ok_slot(int slot) { return slot >= 0 && slot < (int)DQS_SLOTS; }
COLD_TEXT static int dqs_ok_block(int sidx) { return sidx >= 0 && sidx < (int)DQS_BLOCKS; }
COLD_TEXT static dyneq_cfg_t *dqs_rec(int slot, int sidx) { return &g_dqs_slot[slot * (int)DQS_BLOCKS + sidx]; }

/* ---- the store ---- */

COLD_TEXT int dqs_ready(void) { return g_dqs_img != 0; }

COLD_TEXT void dqs_init(void) {
    if (!g_dqs_img) {
        dyneq_cfg_t *live = (dyneq_cfg_t *)sdram_alloc(DQS_BLOCKS * sizeof(dyneq_cfg_t));
        dyneq_cfg_t *slots = live ? (dyneq_cfg_t *)sdram_alloc(DQS_SLOTS * DQS_BLOCKS * sizeof(dyneq_cfg_t)) : 0;
        uint8_t *old = slots ? (uint8_t *)sdram_alloc(DQS_IMG_BYTES) : 0;
        uint8_t *img = old ? (uint8_t *)sdram_alloc(DQS_IMG_BYTES) : 0;
        if (!img) return; /* no SDRAM: every block plays the preset's setting */
        g_dqs_old = old;
        g_dqs_live = live;
        g_dqs_slot = slots;
        g_dqs_img = img;
    }
    for (unsigned b = 0; b < DQS_BLOCKS; b++) dyneq_cfg_default(&g_dqs_live[b]);
    memset(g_dqs_slot, 0, DQS_SLOTS * DQS_BLOCKS * sizeof(dyneq_cfg_t));
}

COLD_TEXT void dqs_slot_load(int slot, const dyneq_cfg_t *legacy) {
    if (!g_dqs_img || !dqs_ok_slot(slot)) return;
    for (int b = 0; b < (int)DQS_BLOCKS; b++) {
        const dyneq_cfg_t *own = dqs_rec(slot, b);
        dqs_clean(&g_dqs_live[b], (own->magic == DYNEQ_MAGIC) ? own : legacy);
    }
}

COLD_TEXT void dqs_live_apply(void) {
    if (!g_dqs_img) return;
    for (int b = 0; b < (int)DQS_BLOCKS; b++) dyneq_set_block_cfg(b, &g_dqs_live[b]);
}

COLD_TEXT void dqs_live_set(int sidx, const dyneq_cfg_t *c) {
    if (!g_dqs_img || !dqs_ok_block(sidx)) return;
    dqs_clean(&g_dqs_live[sidx], c);
    dyneq_set_block_cfg(sidx, &g_dqs_live[sidx]);
}

COLD_TEXT void dqs_live_set_all(const dyneq_cfg_t *c) {
    for (int b = 0; b < (int)DQS_BLOCKS; b++) dqs_live_set(b, c);
}

COLD_TEXT void dqs_live_get(int sidx, const dyneq_cfg_t *legacy, dyneq_cfg_t *out) {
    if (g_dqs_img && dqs_ok_block(sidx)) *out = g_dqs_live[sidx];
    else dqs_clean(out, legacy);
}

COLD_TEXT void dqs_slot_save(int slot, const dyneq_cfg_t *legacy) {
    if (!g_dqs_img || !dqs_ok_slot(slot)) return;
    dyneq_cfg_t base;
    dqs_clean(&base, legacy);
    for (int b = 0; b < (int)DQS_BLOCKS; b++) {
        dyneq_cfg_t *rec = dqs_rec(slot, b);
        if (dqs_same(&g_dqs_live[b], &base)) memset(rec, 0, sizeof(*rec)); /* follows the preset's */
        else *rec = g_dqs_live[b];
    }
}

COLD_TEXT void dqs_slot_clear(int slot) {
    if (g_dqs_img && dqs_ok_slot(slot)) memset(dqs_rec(slot, 0), 0, DQS_BLOCKS * sizeof(dyneq_cfg_t));
}

COLD_TEXT void dqs_slot_set_all(int slot) { dqs_slot_clear(slot); }

COLD_TEXT void dqs_slot_copy(int src, int dst) {
    if (g_dqs_img && dqs_ok_slot(src) && dqs_ok_slot(dst) && src != dst) {
        memcpy(dqs_rec(dst, 0), dqs_rec(src, 0), DQS_BLOCKS * sizeof(dyneq_cfg_t));
    }
}

COLD_TEXT void dqs_slot_get(int slot, int sidx, const dyneq_cfg_t *legacy, dyneq_cfg_t *out) {
    const dyneq_cfg_t *own = (g_dqs_img && dqs_ok_slot(slot) && dqs_ok_block(sidx)) ? dqs_rec(slot, sidx) : 0;
    dqs_clean(out, (own && own->magic == DYNEQ_MAGIC) ? own : legacy);
}

COLD_TEXT void dqs_slot_set(int slot, int sidx, const dyneq_cfg_t *c) {
    if (g_dqs_img && dqs_ok_slot(slot) && dqs_ok_block(sidx)) dqs_clean(dqs_rec(slot, sidx), c);
}

COLD_TEXT int dqs_live_differs(int slot, const dyneq_cfg_t *slot_legacy) {
    if (!g_dqs_img || !dqs_ok_slot(slot)) return 0;
    for (int b = 0; b < (int)DQS_BLOCKS; b++) {
        dyneq_cfg_t saved;
        dqs_slot_get(slot, b, slot_legacy, &saved);
        if (!dqs_same(&g_dqs_live[b], &saved)) return 1;
    }
    return 0;
}

/* ---- flash ---- */

COLD_TEXT static uint32_t dqs_crc(const dqs_hdr_t *h, const uint8_t *recs) {
    uint32_t c = qspi_crc32_update(0xFFFFFFFFu, (const uint8_t *)&h->used, 4u);
    return ~qspi_crc32_update(c, recs, h->used);
}

/* The sectors at DQS_FLASH_OFF into `buf` (DQS_IMG_BYTES): the record bytes, or 0 when they hold none. */
COLD_TEXT static uint32_t dqs_read_flash(uint8_t *buf, int from_flash) {
    if (from_flash) memcpy(buf, (const void *)(0x60000000u + DQS_FLASH_OFF), DQS_IMG_BYTES);
    else if (!qspi_ro_read(DQS_FLASH_OFF, buf, DQS_IMG_BYTES)) return 0u;
    dqs_hdr_t h;
    memcpy(&h, buf, sizeof(h));
    if (h.magic != DQS_MAGIC || h.used > DQS_IMG_BYTES - sizeof(h) || h.used != h.count * DQS_REC_BYTES) return 0u;
    const uint8_t *recs = buf + sizeof(h);
    if (dqs_crc(&h, recs) != h.crc32) return 0u;
    for (uint32_t off = 0u; off < h.used; off += DQS_REC_BYTES) {
        if ((recs[off] >> 4) >= DQS_SLOTS || (recs[off] & 0x0Fu) >= DQS_BLOCKS) return 0u;
        for (uint32_t i = 1u; i < DQS_REC_BYTES; i++) {
            if (recs[off + i] & 0x80u) return 0u;
        }
    }
    return h.used;
}

COLD_TEXT void dqs_load_flash(int from_flash) {
    if (!g_dqs_img) return;
    memset(g_dqs_slot, 0, DQS_SLOTS * DQS_BLOCKS * sizeof(dyneq_cfg_t));
    uint32_t used = dqs_read_flash(g_dqs_old, from_flash);
    const uint8_t *recs = g_dqs_old + sizeof(dqs_hdr_t);
    for (uint32_t off = 0u; off < used; off += DQS_REC_BYTES) {
        dyneq_from_wire(dqs_rec(recs[off] >> 4, recs[off] & 0x0Fu), &recs[off + 1u]);
    }
}

/* Appends record { slot, block, wire } to the image. */
COLD_TEXT static void dqs_img_add(dqs_hdr_t *h, uint32_t slot, uint32_t sidx, const uint8_t *wire) {
    uint8_t *r = g_dqs_img + sizeof(*h) + h->used;
    r[0] = (uint8_t)((slot << 4) | sidx);
    memcpy(&r[1], wire, DYNEQ_WIRE_LEN);
    h->used = (uint16_t)(h->used + DQS_REC_BYTES);
    h->count++;
}

COLD_TEXT int dqs_save_flash(uint16_t draft_mask) {
    if (!g_dqs_img) return 1;
    dqs_hdr_t h = { DQS_MAGIC, 0u, 0u, 0u };
    /* Slots with unsaved edits keep what flash holds for them (as the preset pool does). */
    uint32_t old_used = draft_mask ? dqs_read_flash(g_dqs_old, 0) : 0u;
    const uint8_t *old = g_dqs_old + sizeof(dqs_hdr_t);
    for (uint32_t off = 0u; off < old_used; off += DQS_REC_BYTES) {
        if ((draft_mask >> (old[off] >> 4)) & 1u) dqs_img_add(&h, old[off] >> 4, old[off] & 0x0Fu, &old[off + 1u]);
    }
    for (uint32_t s = 0u; s < DQS_SLOTS; s++) {
        if ((draft_mask >> s) & 1u) continue;
        for (uint32_t b = 0u; b < DQS_BLOCKS; b++) {
            const dyneq_cfg_t *rec = dqs_rec((int)s, (int)b);
            if (rec->magic != DYNEQ_MAGIC) continue;
            uint8_t w[DYNEQ_WIRE_LEN];
            dyneq_to_wire(rec, w);
            dqs_img_add(&h, s, b, w);
        }
    }
    h.crc32 = dqs_crc(&h, g_dqs_img + sizeof(h));
    memcpy(g_dqs_img, &h, sizeof(h));
    uint32_t total = (uint32_t)sizeof(h) + h.used;
    int ok = qspi_write_sector_verified(DQS_FLASH_OFF, g_dqs_img, total < 4096u ? total : 4096u) != 0;
    if (ok && total > 4096u) {
        ok = qspi_write_sector_verified(DQS_FLASH_OFF + 4096u, g_dqs_img + 4096u, total - 4096u) != 0;
    }
    return ok;
}
