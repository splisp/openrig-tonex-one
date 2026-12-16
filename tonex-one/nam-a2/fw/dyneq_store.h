#ifndef TONEX_DYNEQ_STORE_H
#define TONEX_DYNEQ_STORE_H

/* Dynamic EQ settings per block (fw v1.3.73, #79).
 *
 * Every assignable block has its own Dynamic EQ settings (dyneq_cfg_t), in the live preset and in
 * each of the 16 saved ones. They stay with the block when the chain is reordered and when the block
 * plays another type for a while. Until v1.3.72 a preset had one setting that every Dynamic EQ block
 * shared (DYNEQ_SLOTS / g_dsp.dyneq, "the preset's setting"). That one stays, so presets and firmware
 * from before still work both ways:
 *
 *  - a block with no setting of its own plays the preset's setting (presets saved before v1.3.73);
 *  - saving a preset makes the preset's setting the one of its first Dynamic EQ block in chain
 *    order (what older firmware plays for all of them), and keeps a block's own setting only when
 *    it differs from that;
 *  - an editor that sends a setting without a block (before v1.3.73) sets it for every block.
 *
 * Storage: SDRAM, for the live preset and the 16 slots. Saved slots go to two flash sectors of their
 * own (DQS_FLASH_OFF), written with the presets, as records { slot << 4 | block, 32 wire bytes }.
 * The preset pool's format is unchanged. Without SDRAM there is no store: every block plays the
 * preset's setting, as before v1.3.73. */

#include <stdint.h>

#include "cold.h"
#include "dyneq.h"

#define DQS_FLASH_OFF     0x102000u /* two 4 KB sectors after the per-type memory (ptype.h) */
#define DQS_FLASH_SECTORS 2u
#define DQS_BLOCKS        FX_ASSIGNABLE_SLOTS /* fx_slot_index order */
#define DYNEQ_WIRE_LEN    32u /* 4 x <freq q gain range thr att rel flags>, 7-bit */

COLD_TEXT void dyneq_to_wire(const dyneq_cfg_t *c, uint8_t w[DYNEQ_WIRE_LEN]);
COLD_TEXT void dyneq_from_wire(dyneq_cfg_t *c, const uint8_t w[DYNEQ_WIRE_LEN]);

COLD_TEXT void dqs_init(void);                    /* dsp_init: no block has its own setting */
COLD_TEXT int  dqs_ready(void);                   /* 1 when SDRAM holds the store */
COLD_TEXT void dqs_load_flash(int from_flash);    /* boot: the saved slots' settings */
COLD_TEXT int  dqs_save_flash(uint16_t draft_mask);  /* with a preset save: 1 ok/unchanged, 0 failed */

/* The live preset. `legacy` = the preset's setting (g_dsp.dyneq). */
COLD_TEXT void dqs_slot_load(int slot, const dyneq_cfg_t *legacy);   /* live := the slot's */
COLD_TEXT void dqs_live_apply(void);                                 /* the engine plays live */
COLD_TEXT void dqs_live_set(int sidx, const dyneq_cfg_t *c);         /* one block, live */
COLD_TEXT void dqs_live_set_all(const dyneq_cfg_t *c);               /* every block, live */
COLD_TEXT void dqs_live_get(int sidx, const dyneq_cfg_t *legacy, dyneq_cfg_t *out);

/* The saved slots. `legacy` = that slot's preset setting (DYNEQ_SLOTS[slot]). */
COLD_TEXT void dqs_slot_save(int slot, const dyneq_cfg_t *legacy);   /* slot := live */
COLD_TEXT void dqs_slot_clear(int slot);
COLD_TEXT void dqs_slot_copy(int src, int dst);
COLD_TEXT void dqs_slot_get(int slot, int sidx, const dyneq_cfg_t *legacy, dyneq_cfg_t *out);
COLD_TEXT void dqs_slot_set(int slot, int sidx, const dyneq_cfg_t *c);
COLD_TEXT void dqs_slot_set_all(int slot);                           /* every block follows `legacy` again */
/* 1 when a block of the live preset plays something else than slot `slot` saved. */
COLD_TEXT int  dqs_live_differs(int slot, const dyneq_cfg_t *slot_legacy);

#endif /* TONEX_DYNEQ_STORE_H */
