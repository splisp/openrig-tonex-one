/* Starter presets for the Dynamic EQ (dyneq.h): the three uses it was designed for.
 * Contributed by @ikaridubwarrior-prog (MIT).
 *
 * Each one is a complete dyneq_cfg_t plus the starting position of the three block macros
 * (p[0] Amount, p[1] Level, p[2] Threshold). The bands that are off are spare: they keep a sensible
 * tuning, so turning one on in the editor starts from something usable.
 *
 * The thresholds are levels of each band's own detector in dBFS, tuned on one post-cab guitar
 * recording (a palm-muted riff peaking at about -4 dBFS). Another amp, gain or output level
 * moves them: the Threshold macro (p[2]) shifts all of them together by up to +-12 dB.
 *
 * Band bytes: { freq_cc, q_cc, gain_cc, range_cc, thr_cc, att_cc, rel_cc, flags }; the comments give
 * what they decode to. flags = ON (bit 0) | knee << 1, knee in dB = 1 + 0.5 x value. */
#ifndef TONEX_DYNEQ_PRESETS_H
#define TONEX_DYNEQ_PRESETS_H

#include "dyneq.h"

typedef struct {
    const char  *name;
    uint8_t      amount, level, thr;  /* p[0], p[1], p[2] */
    dyneq_cfg_t  cfg;
} dyneq_preset_t;

enum { DYNEQ_PRESET_PALM_MUTE = 0, DYNEQ_PRESET_CAB_FIZZ = 1, DYNEQ_PRESET_MID_RESONANCE = 2, DYNEQ_PRESET_COUNT = 3 };

static const dyneq_preset_t g_dyneq_presets[DYNEQ_PRESET_COUNT] = {
    { "Palm-Mute Low Tighten", 127u, 64u, 64u, { DYNEQ_MAGIC, 0u, {
        { 31u, 36u, 64u, 48u, 97u, 50u, 61u, 29u }, /* ON  ~108 Hz Q1.0  -6 dB  thr -14.2  4 ms / 91 ms  knee 8 : the boom of the low strings */
        { 44u, 43u, 64u, 56u, 93u, 55u, 57u, 21u }, /* ON  ~219 Hz Q1.2  -3 dB  thr -16.1  5 ms / 79 ms  knee 6 : the box under it         */
        { 65u, 91u, 64u, 53u, 70u, 60u, 49u, 20u }, /* off ~686 Hz Q4.0  -4 dB  thr -27    6 ms / 59 ms  knee 6                            */
        { 98u, 52u, 64u, 51u, 78u, 33u, 44u, 12u }, /* off ~4.1 kHz Q1.5 -5 dB  thr -23    2 ms / 49 ms  knee 4                            */
    } } },
    { "Cab Fizz Tame", 127u, 64u, 64u, { DYNEQ_MAGIC, 0u, {
        { 106u, 36u, 64u, 48u, 74u, 26u, 38u, 13u }, /* ON  ~6.4 kHz Q1.0 -6 dB  thr -25    1.5 ms / 40 ms knee 4 : the fizz     */
        {  97u, 52u, 64u, 53u, 80u, 33u, 44u, 13u }, /* ON  ~3.9 kHz Q1.5 -4 dB  thr -22    2 ms / 49 ms  knee 4 : the bite          */
        { 31u, 36u, 64u, 48u, 97u, 50u, 61u, 28u }, /* off ~108 Hz Q1.0  -6 dB  thr -14                                                */
        { 65u, 91u, 64u, 53u, 70u, 60u, 49u, 20u }, /* off ~686 Hz Q4.0  -4 dB  thr -27                                                */
    } } },
    { "Midrange Resonance", 127u, 64u, 64u, { DYNEQ_MAGIC, 0u, {
        { 65u, 91u, 64u, 53u, 70u, 60u, 49u, 21u }, /* ON  ~686 Hz Q4.0  -4 dB  thr -27    6 ms / 59 ms  knee 6 : move it onto the resonance */
        { 77u, 91u, 64u, 56u, 68u, 60u, 49u, 12u }, /* off ~1.3 kHz Q4.0 -3 dB  thr -28    6 ms / 59 ms  knee 4 : a second one if needed     */
        { 31u, 36u, 64u, 48u, 97u, 50u, 61u, 28u }, /* off ~108 Hz Q1.0  -6 dB  thr -14                                                */
        { 98u, 52u, 64u, 51u, 78u, 33u, 44u, 12u }, /* off ~4.1 kHz Q1.5 -5 dB  thr -23                                                */
    } } },
};

#endif /* TONEX_DYNEQ_PRESETS_H */
