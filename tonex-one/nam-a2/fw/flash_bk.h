/* Step 2 stock backup, verified sector by sector (#31, fw v1.3.70).
 *
 * The check pass reads the whole chip once and keeps one CRC-32 per 4 KB sector. The download
 * then reads each sector twice more, back to back, through two controller paths; all three reads
 * must agree. A sector where they don't is read FLASH_BK_VOTES more times per 512-byte chunk,
 * spread over ~20 ms, and each bit takes the value most of those reads gave. Every bit the reads
 * disagreed on is reported, so the editor can show it before the backup counts.
 *
 * Why: on some pedals a few flash cells read differently from one read to the next, always in one
 * small spot (froggy666uk 0x2748C0.., stedag69 0x1407F4..). Reads close together tend to agree,
 * so the check pass, read seconds to minutes earlier, is what catches them. Healthy sectors cost
 * two fast on-chip reads, hidden behind the USB transfer of the sector before.
 *
 * No hardware here: reads go through flash_bk_io_t (qspi_ro on the pedal, a model in the tests). */
#ifndef FLASH_BK_H
#define FLASH_BK_H

#include <stdint.h>
#include "cold.h"

#define FLASH_BK_SECTOR      4096u
#define FLASH_BK_MAX_SECTORS 4096u /* 16 MB */
#define FLASH_BK_CHUNK       512u  /* bytes per FLASH_VCHUNK reply */
#define FLASH_BK_VOTES       17u   /* reads per chunk when the first ones disagree (odd: no ties) */
#define FLASH_BK_VOTE_GAP_US 1200u /* between two of those reads */
#define FLASH_BK_WEAK_MAX    64u   /* reported bits per sector */
#define FLASH_BK_WEAK_CHUNK  32u   /* per chunk; more and the sector counts as unreadable */
#define FLASH_BK_SECTOR_DIFFERED 0xFFu /* `bit` of a whole-sector report */
#define FLASH_BK_SCRATCH     (FLASH_BK_CHUNK * 8u)

/* flash_bk_load_sector results */
#define FLASH_BK_OK        1
#define FLASH_BK_READ_FAIL 0
#define FLASH_BK_UNSTABLE  3 /* more weak bits than a chunk may report: not weak cells, a bad read */

typedef struct {
    /* Reads flash; `alt` takes the controller's other path (AHB READADDROPT). 1 = ok. */
    int (*read)(uint32_t off, uint8_t *dst, uint32_t len, uint8_t alt);
    void (*pause_us)(uint32_t us);
    uint32_t (*crc32)(const uint8_t *d, uint32_t len);
} flash_bk_io_t;

typedef struct {
    uint16_t idx;  /* byte in the sector (0 for a whole-sector report) */
    uint8_t  bit;  /* 0..7, or FLASH_BK_SECTOR_DIFFERED: every vote unanimous, yet not what the
                    * check pass read (a cell that reads one way for a while, then the other) */
    uint8_t  ones; /* of the FLASH_BK_VOTES reads, how many gave 1 */
} flash_bk_weak_t;

/* Takes the buffers from SDRAM (boot, before looper_init). 1 = ok. */
COLD_CALL int flash_bk_alloc(void);
/* 1 when the buffers are there and a `flash_size` chip fits them. */
COLD_CALL int flash_bk_ready(uint32_t flash_size);
/* The check pass; `tick` after each sector. Forgets the loaded sector. 1 = ok. */
COLD_CALL int flash_bk_check_pass(const flash_bk_io_t *io, uint32_t flash_size, void (*tick)(void));
/* Loads sector `sec` (verified, voted where the reads disagree) unless it is already loaded. */
COLD_CALL int flash_bk_load_sector(const flash_bk_io_t *io, uint32_t flash_size, uint32_t sec);
COLD_CALL const uint8_t *flash_bk_sector(void);
/* The loaded sector's weak bits. */
COLD_CALL uint32_t flash_bk_weak(const flash_bk_weak_t **out);
/* The check pass's CRC-32 per sector (for the editor to check its saved image against). */
COLD_CALL uint32_t flash_bk_check_crcs(const uint32_t **out, uint32_t flash_size);
/* FLASH_BK_SCRATCH bytes the caller may use until the next flash_bk_load_sector. */
COLD_CALL uint8_t *flash_bk_scratch(void);

#endif
