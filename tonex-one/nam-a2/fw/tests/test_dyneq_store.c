/* Host unit tests for the per-block Dynamic EQ store (fw/dyneq_store.c, v1.3.73, #79): the live
 * preset and the saved slots, presets from before v1.3.73, and the flash sectors (draft-safe).
 *   sh fw/tests/run_host_tests.sh */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../dyneq.c"
#include "../dyneq_store.c"

static int g_fail;
#define CHECK(cond) do { if (!(cond)) { printf("  FAIL %s:%d  %s\n", __FILE__, __LINE__, #cond); g_fail = 1; } } while (0)

static uint8_t g_flash[DQS_IMG_BYTES];
static int g_flash_writes;

void *sdram_alloc(size_t bytes) { return calloc(1, bytes); }
int qspi_ro_read(uint32_t off, uint8_t *dst, uint32_t len) {
    if (off < DQS_FLASH_OFF || off + len > DQS_FLASH_OFF + DQS_IMG_BYTES) return 0;
    memcpy(dst, g_flash + (off - DQS_FLASH_OFF), len);
    return 1;
}
int qspi_write_sector_verified(uint32_t off, const uint8_t *data, uint32_t len) {
    if (off < DQS_FLASH_OFF || (off - DQS_FLASH_OFF) % 4096u || off + 4096u > DQS_FLASH_OFF + DQS_IMG_BYTES || len > 4096u) return 0;
    memset(g_flash + (off - DQS_FLASH_OFF), 0xFF, 4096u);
    memcpy(g_flash + (off - DQS_FLASH_OFF), data, len);
    g_flash_writes++;
    return 1;
}
uint32_t qspi_crc32_update(uint32_t c, const uint8_t *d, uint32_t n) {
    for (uint32_t i = 0; i < n; i++) {
        c ^= d[i];
        for (int k = 0; k < 8; k++) c = (c >> 1) ^ (0xEDB88320u & (0u - (c & 1u)));
    }
    return c;
}

static dyneq_cfg_t cfg_with(uint8_t freq) {
    dyneq_cfg_t c;
    dyneq_cfg_default(&c);
    c.band[0].freq_cc = freq;
    return c;
}
static uint8_t live_freq(int sidx) { dyneq_cfg_t c; dqs_live_get(sidx, 0, &c); return c.band[0].freq_cc; }
static uint8_t engine_freq(int sidx) { dyneq_cfg_t c; dyneq_get_block_cfg(sidx, &c); return c.band[0].freq_cc; }
static uint8_t slot_freq(int slot, int sidx, const dyneq_cfg_t *legacy) {
    dyneq_cfg_t c;
    dqs_slot_get(slot, sidx, legacy, &c);
    return c.band[0].freq_cc;
}

static void fresh(void) {
    CHECK(dyneq_init());
    dqs_init();
    memset(g_flash, 0xFF, sizeof(g_flash));
    g_flash_writes = 0;
}

static void an_old_preset_plays_its_one_setting_on_every_block(void) {
    printf("a preset saved before v1.3.73: every block plays the preset's setting\n");
    fresh();
    dyneq_cfg_t legacy = cfg_with(40);
    dqs_slot_load(3, &legacy);
    dqs_live_apply();
    for (int b = 0; b < (int)DQS_BLOCKS; b++) CHECK(live_freq(b) == 40 && engine_freq(b) == 40);
    CHECK(!dqs_live_differs(3, &legacy));
}

static void each_block_keeps_its_own_and_saving_keeps_only_what_differs(void) {
    printf("each block keeps its own setting; a save keeps the ones that differ from the preset's\n");
    fresh();
    dyneq_cfg_t legacy = cfg_with(40);
    dqs_slot_load(2, &legacy);
    dqs_live_apply();
    dyneq_cfg_t a = cfg_with(70), b = cfg_with(90);
    dqs_live_set(3, &a);
    dqs_live_set(8, &b);
    CHECK(engine_freq(3) == 70 && engine_freq(8) == 90 && engine_freq(0) == 40);
    CHECK(dqs_live_differs(2, &legacy));
    /* dsp_dyneq_save: the preset's setting becomes the first Dynamic EQ block's (say block 8) */
    dyneq_cfg_t first = b;
    dqs_slot_save(2, &first);
    CHECK(dqs_rec(2, 8)->magic != DYNEQ_MAGIC); /* same as the preset's: no record */
    CHECK(dqs_rec(2, 3)->magic == DYNEQ_MAGIC);
    CHECK(dqs_rec(2, 0)->magic == DYNEQ_MAGIC); /* 40 differs from 90 now */
    CHECK(!dqs_live_differs(2, &first));
    CHECK(slot_freq(2, 3, &first) == 70 && slot_freq(2, 8, &first) == 90 && slot_freq(2, 0, &first) == 40);
    /* Another preset and back */
    dqs_slot_load(5, &legacy);
    CHECK(live_freq(3) == 40);
    dqs_slot_load(2, &first);
    CHECK(live_freq(3) == 70 && live_freq(8) == 90 && live_freq(0) == 40);
}

static void an_old_editor_sets_every_block(void) {
    printf("an editor before v1.3.73 (no block): every block gets the setting\n");
    fresh();
    dyneq_cfg_t legacy = cfg_with(40), x = cfg_with(55);
    dqs_slot_load(0, &legacy);
    dqs_live_set(4, &x);
    dqs_live_set_all(&legacy);
    for (int b = 0; b < (int)DQS_BLOCKS; b++) CHECK(live_freq(b) == 40);
    dqs_slot_set(1, 4, &x);
    dqs_slot_set_all(1);
    CHECK(slot_freq(1, 4, &legacy) == 40);
}

static void copy_clear_and_bad_input(void) {
    printf("copy and clear a slot; bad slots and blocks do nothing\n");
    fresh();
    dyneq_cfg_t legacy = cfg_with(40), x = cfg_with(66);
    dqs_slot_set(1, 2, &x);
    dqs_slot_copy(1, 9);
    CHECK(slot_freq(9, 2, &legacy) == 66);
    dqs_slot_clear(1);
    CHECK(slot_freq(1, 2, &legacy) == 40 && slot_freq(9, 2, &legacy) == 66);
    dqs_slot_set(16, 0, &x);
    dqs_slot_set(0, 10, &x);
    dqs_live_set(-1, &x);
    dqs_slot_copy(0, 16);
    CHECK(slot_freq(0, 0, &legacy) == 40);
    dyneq_cfg_t bad = x;
    bad.band[1].gain_cc = 0xFF; /* not 7-bit: cleaned */
    dqs_live_set(1, &bad);
    dyneq_cfg_t got;
    dqs_live_get(1, 0, &got);
    CHECK(got.band[1].gain_cc == 0x7F);
}

static void flash_round_trip_and_drafts_keep_what_flash_holds(void) {
    printf("flash: saved settings come back at boot; slots with unsaved edits keep what flash holds\n");
    fresh();
    dyneq_cfg_t legacy = cfg_with(40), a = cfg_with(70), b = cfg_with(90);
    dqs_slot_set(0, 1, &a);
    dqs_slot_set(7, 9, &b);
    CHECK(dqs_save_flash(0));
    CHECK(g_flash_writes == 1);
    dqs_init();
    dqs_load_flash(0);
    CHECK(slot_freq(0, 1, &legacy) == 70 && slot_freq(7, 9, &legacy) == 90 && slot_freq(7, 1, &legacy) == 40);
    /* Slot 7 has unsaved edits: a save of slot 0 leaves what flash holds for 7 */
    dyneq_cfg_t c = cfg_with(20);
    dqs_slot_set(7, 9, &c);
    dqs_slot_set(0, 1, &c);
    CHECK(dqs_save_flash(1u << 7));
    dqs_init();
    dqs_load_flash(0);
    CHECK(slot_freq(0, 1, &legacy) == 20 && slot_freq(7, 9, &legacy) == 90);
    /* A broken image is ignored */
    g_flash[20] ^= 0x01;
    dqs_init();
    dqs_load_flash(0);
    CHECK(slot_freq(0, 1, &legacy) == 40);
}

static void every_record_fits_in_two_sectors(void) {
    printf("all 16 slots x 10 blocks with their own setting: two sectors, all back\n");
    fresh();
    for (int s = 0; s < 16; s++) for (int b = 0; b < (int)DQS_BLOCKS; b++) {
        dyneq_cfg_t c = cfg_with((uint8_t)(s * 7 + b));
        dqs_slot_set(s, b, &c);
    }
    CHECK(dqs_save_flash(0));
    CHECK(g_flash_writes == 2);
    dqs_init();
    dqs_load_flash(0);
    dyneq_cfg_t legacy = cfg_with(127);
    int ok = 1;
    for (int s = 0; s < 16; s++) for (int b = 0; b < (int)DQS_BLOCKS; b++) ok &= slot_freq(s, b, &legacy) == (uint8_t)(s * 7 + b);
    CHECK(ok);
}

static void wire_round_trip(void) {
    printf("wire format: 32 bytes, 7-bit, round trip\n");
    dyneq_cfg_t a = cfg_with(99), b;
    a.band[3].flags = 0x55;
    uint8_t w[DYNEQ_WIRE_LEN];
    dyneq_to_wire(&a, w);
    for (unsigned i = 0; i < DYNEQ_WIRE_LEN; i++) CHECK(!(w[i] & 0x80u));
    dyneq_from_wire(&b, w);
    CHECK(b.magic == DYNEQ_MAGIC && memcmp(a.band, b.band, sizeof(a.band)) == 0);
}

int main(void) {
    an_old_preset_plays_its_one_setting_on_every_block();
    each_block_keeps_its_own_and_saving_keeps_only_what_differs();
    an_old_editor_sets_every_block();
    copy_clear_and_bad_input();
    flash_round_trip_and_drafts_keep_what_flash_holds();
    every_record_fits_in_two_sectors();
    wire_round_trip();
    printf(g_fail ? "test_dyneq_store: FAILED\n" : "test_dyneq_store: all passed\n");
    return g_fail;
}
