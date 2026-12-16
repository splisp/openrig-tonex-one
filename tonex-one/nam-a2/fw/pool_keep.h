/* What a preset Save writes for presets that hold unsaved edits (v1.3.72).
 *
 * The preset pool (OCRAM2 0x20248000.., QSPI_PERSIST_POOL_LEN) is written to flash whole, 4 KB at a
 * time, whenever anything is saved: a preset, a name, a cleared slot, auto-save. A preset with
 * unsaved edits (g_draft_mask) holds them in that RAM too: its records (FX chain, EQ, knobs, 4-Tap,
 * tempo, Dynamic EQ, NAM calibration, cuts, reverb extras) and the capture and IR pool entries it
 * plays. Saving another preset must not save those edits, so the bytes that belong to its saved
 * preset are taken from flash instead of RAM.
 *
 * dsp.c lists those byte ranges (dsp_saved_slot_ranges); pool_keep_patch() puts them into one
 * sector buffer. Pure: host tests in tests/test_pool_keep.c. */
#ifndef POOL_KEEP_H
#define POOL_KEEP_H

#include <stdint.h>

typedef struct {
    uint32_t off; /* pool-relative */
    uint32_t len;
} pool_range_t;

/* Ranges one preset can need: its records (the slot record in two parts, around its name) and up
 * to four pool entries (NAM 1 / NAM 2 captures, Cab 1 / Cab 2 IRs). */
#define POOL_KEEP_MAX_RANGES 20

/* Reads `len` saved bytes at pool-relative `off` from flash. Returns 0 on failure. */
typedef int (*pool_read_fn)(uint32_t off, uint8_t *dst, uint32_t len);

/* `buf` holds the RAM copy of the sector at pool-relative [sec_off, sec_off + sec_len). Copies the
 * saved bytes of every range (or the part of it) that falls in that sector into `buf`.
 * Returns how many ranges touched the sector, or -1 if a flash read failed (buf is then partly
 * patched: write the RAM sector instead, as firmware before v1.3.72 did). */
static inline int pool_keep_patch(uint8_t *buf, uint32_t sec_off, uint32_t sec_len,
                                  const pool_range_t *r, int n, pool_read_fn read) {
    int touched = 0;
    for (int i = 0; i < n; i++) {
        uint32_t a = r[i].off, b = r[i].off + r[i].len;
        if (r[i].len == 0u || b <= sec_off || a >= sec_off + sec_len) continue;
        if (a < sec_off) a = sec_off;
        if (b > sec_off + sec_len) b = sec_off + sec_len;
        if (!read(a, buf + (a - sec_off), b - a)) return -1;
        touched++;
    }
    return touched;
}

#endif
