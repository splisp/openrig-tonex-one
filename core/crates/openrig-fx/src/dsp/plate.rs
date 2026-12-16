//! Figure-of-eight reverb tank for Reverb models 5 (Studio Plate), 6 (Cloud) and 7 (Shimmer
//! Plate, fw v1.3.71: a pitch shifter beside each half's feedback, see [`Plate::block`]): firmware
//! `fx_plate.c` (fw v1.3.57, 24 kHz 32-bit float tank with 2nd-order 8.5 kHz Butterworth
//! anti-aliasing and reconstruction filters), arithmetic for arithmetic.
//!
//! Built from the block diagram and delay table in Jon Dattorro, "Effect Design, Part 1:
//! Reverberator and Other Filters", J. Audio Eng. Soc. 45(9), 1997: a bandwidth filter and four
//! input diffusers feed a tank of two cross-coupled halves (modulated allpass, delay, damping,
//! decay, allpass, delay); fourteen taps inside the tank make the stereo output.

use crate::math::lfo_sin_approx;

/// 32-bit float samples for the fast (DTCM/OCRAM) and slow (SDRAM) halves of the 24 kHz tank.
pub const PLATE_FAST_SAMPLES: usize = 6_900;
pub const PLATE_SLOW_SAMPLES: usize = 8_200;
pub const PLATE_MEM_SAMPLES: usize = PLATE_FAST_SAMPLES + PLATE_SLOW_SAMPLES;

// 2nd-order Butterworth LPF @ 8.5 kHz / 48 kHz (Direct Form II Transposed).
const AA_B0: f32 = 0.170_733;
const AA_B1: f32 = 0.341_467;
const AA_B2: f32 = 0.170_733;
const AA_A1: f32 = -0.540_870;
const AA_A2: f32 = 0.223_803;

#[inline(always)]
fn aa_step(x: f32, z1: &mut f32, z2: &mut f32) -> f32 {
    let y = AA_B0 * x + *z1;
    *z1 = AA_B1 * x - AA_A1 * y + *z2;
    *z2 = AA_B2 * x - AA_A2 * y;
    y
}

#[inline(always)]
fn pl_clamp(x: f32) -> f32 {
    if x > 4.0 {
        4.0
    } else if x < -4.0 {
        -4.0
    } else {
        x
    }
}

/// Paper length (29,761 Hz) to samples at full 24 kHz size.
const K_TANK: f32 = 0.661_268;
/// Ring room past a modulated allpass's base length.
const MODX: u16 = 40;

// Full-size ring lengths at 24 kHz.
const L_IN: [u16; 4] = [115, 86, 306, 223];
const L_AP1: u16 = 444;
const L_D1: u16 = 2945;
const L_AP2: u16 = 1190;
const L_D2: u16 = 2460;
const L_AP3: u16 = 600;
const L_D3: u16 = 2789;
const L_AP4: u16 = 1756;
const L_D4: u16 = 2092;

const FAST_FULL: [u16; 9] =
    [L_IN[0], L_IN[1], L_IN[2], L_IN[3], L_AP1 + MODX, L_AP2, L_AP3 + MODX, L_AP4, L_D4];
const SLOW_FULL: [u16; 3] = [L_D1, L_D2, L_D3];

const _: () = {
    let mut n = 0usize;
    let mut i = 0;
    while i < 9 {
        n += FAST_FULL[i] as usize;
        i += 1;
    }
    assert!(n <= PLATE_FAST_SAMPLES);
    let mut m = 0usize;
    let mut j = 0;
    while j < 3 {
        m += SLOW_FULL[j] as usize;
        j += 1;
    }
    assert!(m <= PLATE_SLOW_SAMPLES);
};

/// The paper's output taps (29,761 Hz samples). Left: D3, D3, AP4, D4, D1, AP2, D2;
/// right: D1, D1, AP2, D2, D3, AP4, D4.
const TAP_L: [u16; 7] = [266, 2974, 1913, 1996, 1990, 187, 1066];
const TAP_R: [u16; 7] = [353, 3627, 1228, 2673, 2111, 335, 121];

/// One ring in the tank's memory (`plate_line_t`).
#[derive(Clone, Copy, Default)]
struct Line {
    off: u16,
    len: u16,
    idx: u16,
}

impl Line {
    #[inline(always)]
    fn adv(&mut self) {
        self.idx += 1;
        if self.idx >= self.len {
            self.idx = 0;
        }
    }

    #[inline(always)]
    fn delay(&mut self, m: &mut [f32], x: f32) -> f32 {
        let p = (self.off + self.idx) as usize;
        let y = m[p];
        m[p] = pl_clamp(x);
        self.adv();
        y
    }

    #[inline(always)]
    fn allpass(&mut self, m: &mut [f32], x: f32, g: f32) -> f32 {
        let p = (self.off + self.idx) as usize;
        let b = m[p];
        let w = x + g * b;
        m[p] = pl_clamp(w);
        self.adv();
        b - g * w
    }

    #[inline(always)]
    fn allpass_mod(&mut self, m: &mut [f32], x: f32, g: f32, d: f32) -> f32 {
        let di = d as u32;
        let fr = d - di as f32;
        let (len, idx, off) = (self.len as u32, self.idx as u32, self.off as usize);
        let r0 = if idx >= di { idx - di } else { idx + len - di };
        let r1 = if r0 == 0 { len - 1 } else { r0 - 1 };
        let b = m[off + r0 as usize] * (1.0 - fr) + m[off + r1 as usize] * fr;
        let w = x + g * b;
        m[off + idx as usize] = pl_clamp(w);
        self.adv();
        b - g * w
    }

    #[inline(always)]
    fn tap(&self, m: &[f32], d: u16) -> f32 {
        let p = if self.idx >= d { self.idx - d } else { self.idx + self.len - d };
        m[(self.off + p) as usize]
    }
}

fn pl_len(full: u16, size: f32) -> u16 {
    let n = (full as f32 * size + 0.5) as u32;
    if n < 2 { 2 } else { n as u16 }
}

/// Layout: Studio Plate, Cloud or Shimmer Plate (Cloud-sized).
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum PlateMode {
    #[default]
    None,
    Plate,
    Cloud,
    Shimmer,
}

/// Shimmer Plate pitch shifter: two crossfaded grains of `SHIM_GRAIN` samples in a ring.
const SHIM_N: usize = 2048;
const SHIM_MASK: u32 = SHIM_N as u32 - 1;
const SHIM_GRAIN: f32 = 1536.0;
/// One-pole high-pass, 150 Hz at 24 kHz, twice after the shifter (12 dB/oct: one stage let a
/// -1 octave tail hold for ever on the pedal).
const SHIM_HP: f32 = 0.9622;
/// One-pole low-pass, ~5 kHz at 24 kHz (two in a row), before it: no octave-up aliasing.
const SHIM_LP: f32 = 0.7300;
/// The shifted share at Shimmer 100 %.
const SHIM_MAX: f32 = 0.40;
/// Pitch ratio of each half per interval (`ToneCfg::shimmer_interval`).
const SHIM_RATIO: [[f32; 2]; 4] = [[2.0, 2.0], [1.498_307_1, 1.498_307_1], [2.0, 1.498_307_1], [0.5, 0.5]];

#[inline(always)]
fn shim_read(ring: &[f32], wr: u32, d: f32) -> f32 {
    let di = d as u32;
    let fr = d - di as f32;
    let a = ring[(wr.wrapping_sub(di) & SHIM_MASK) as usize];
    let b = ring[(wr.wrapping_sub(di + 1) & SHIM_MASK) as usize];
    a + fr * (b - a)
}

/// Stores `x`, returns it shifted (`shim_step`): two grains half a period apart, each faded out
/// (sin^2) where its delay jumps; their gains always sum to 1.
#[inline(always)]
fn shim_step(ring: &mut [f32], wr: u32, ph: &mut u32, inc: i32, x: f32) -> f32 {
    ring[(wr & SHIM_MASK) as usize] = x;
    let p1 = *ph;
    let p2 = p1.wrapping_add(0x8000_0000);
    *ph = p1.wrapping_add(inc as u32);
    let d1 = 1.0 + p1 as f32 * (SHIM_GRAIN / 4_294_967_296.0);
    let d2 = 1.0 + p2 as f32 * (SHIM_GRAIN / 4_294_967_296.0);
    let s = lfo_sin_approx(p1 >> 1);
    let w1 = s * s;
    w1 * shim_read(ring, wr, d1) + (1.0 - w1) * shim_read(ring, wr, d2)
}

#[derive(Clone, Copy, Default)]
struct State {
    in_ap: [Line; 4],
    ap1: Line,
    d1: Line,
    ap2: Line,
    d2: Line,
    ap3: Line,
    d3: Line,
    ap4: Line,
    d4: Line,
    tap_l: [u16; 7],
    tap_r: [u16; 7],
    mod_base1: f32,
    mod_base3: f32,
    mod_exc: f32,
    lfo1: u32,
    lfo3: u32,
    lfo1_inc: u32,
    lfo3_inc: u32,
    in_g1: f32,
    in_g2: f32,
    bw: f32,
    dec_lo: f32,
    dec_span: f32,
    damp_lo: f32,
    damp_span: f32,
    out_g: f32,
    bw_lp: f32,
    damp_l: f32,
    damp_r: f32,
    tail_l: f32,
    tail_r: f32,
    prev_l: f32,
    prev_r: f32,
    aa_in_z1: f32,
    aa_in_z2: f32,
    aa_ol_z1: f32,
    aa_ol_z2: f32,
    aa_or_z1: f32,
    aa_or_z2: f32,
    shim_ph: [u32; 2],
    shim_inc: [i32; 2],
    shim_lp: [[f32; 2]; 2],
    shim_hx: [f32; 2],
    shim_hy: [f32; 2],
    shim_hx2: [f32; 2],
    shim_hy2: [f32; 2],
    shim_wr: u32,
    /// The interval `shim_inc` is set for (0xFF: not yet).
    shim_iv: u8,
    mode: PlateMode,
}

/// One figure-of-eight tank with its own 32-bit float memory (~60.4 KB, Shimmer Plate's two
/// shifter rings ~16 KB more).
pub struct Plate {
    fast: Vec<f32>,
    slow: Vec<f32>,
    shim: Vec<f32>,
    s: State,
}

impl Default for Plate {
    fn default() -> Self {
        Self::new()
    }
}

impl Plate {
    pub fn new() -> Self {
        Self {
            fast: vec![0.0; PLATE_FAST_SAMPLES],
            slow: vec![0.0; PLATE_SLOW_SAMPLES],
            shim: vec![0.0; 2 * SHIM_N],
            s: State::default(),
        }
    }

    pub fn mode(&self) -> PlateMode {
        self.s.mode
    }

    pub fn reset(&mut self) {
        self.fast.fill(0.0);
        self.slow.fill(0.0);
        self.shim.fill(0.0);
        self.s = State::default();
    }

    fn setup(&mut self, mode: PlateMode) {
        self.fast.fill(0.0);
        self.slow.fill(0.0);
        self.shim.fill(0.0);
        let cloud = mode != PlateMode::Plate; // Shimmer Plate: the Cloud-sized tank
        let size = if cloud { 1.0 } else { 0.72 };
        let s = &mut self.s;
        let mut off = 0u16;
        for (i, full) in FAST_FULL.iter().enumerate() {
            let len = if i < 4 { *full } else { pl_len(*full, size) };
            let line = Line { off, len, idx: 0 };
            match i {
                0..=3 => s.in_ap[i] = line,
                4 => s.ap1 = line,
                5 => s.ap2 = line,
                6 => s.ap3 = line,
                7 => s.ap4 = line,
                _ => s.d4 = line,
            }
            off += full;
        }
        let mut soff = 0u16;
        for (i, full) in SLOW_FULL.iter().enumerate() {
            let line = Line { off: soff, len: pl_len(*full, size), idx: 0 };
            match i {
                0 => s.d1 = line,
                1 => s.d2 = line,
                _ => s.d3 = line,
            }
            soff += full;
        }
        s.ap1.len = pl_len(L_AP1, size) + MODX;
        s.ap3.len = pl_len(L_AP3, size) + MODX;
        s.mod_base1 = pl_len(L_AP1, size) as f32 + 0.5 * MODX as f32;
        s.mod_base3 = pl_len(L_AP3, size) as f32 + 0.5 * MODX as f32;
        for i in 0..7 {
            s.tap_l[i] = pl_len(TAP_L[i], K_TANK * size);
            s.tap_r[i] = pl_len(TAP_R[i], K_TANK * size);
        }
        if mode == PlateMode::Shimmer {
            s.mod_exc = 3.0;
            s.lfo1_inc = 53_687;
            s.lfo3_inc = 71_583;
            s.in_g1 = 0.78;
            s.in_g2 = 0.68;
            s.bw = 0.50;
            s.dec_lo = 0.60;
            s.dec_span = 0.385;
            s.damp_lo = 0.10;
            s.damp_span = 0.60;
            s.out_g = 9.6;
        } else if cloud {
            s.mod_exc = 6.0;
            s.lfo1_inc = 42_950;
            s.lfo3_inc = 59_056;
            s.in_g1 = 0.80;
            s.in_g2 = 0.70;
            s.bw = 0.34;
            s.dec_lo = 0.62;
            s.dec_span = 0.365;
            s.damp_lo = 0.22;
            s.damp_span = 0.60;
            s.out_g = 10.0;
        } else {
            s.mod_exc = 2.0;
            s.lfo1_inc = 116_322;
            s.lfo3_inc = 105_585;
            s.in_g1 = 0.75;
            s.in_g2 = 0.625;
            s.bw = 0.55;
            s.dec_lo = 0.25;
            s.dec_span = 0.68;
            s.damp_lo = 0.12;
            s.damp_span = 0.66;
            s.out_g = 9.5;
        }
        s.lfo1 = 0;
        s.lfo3 = 0x4000_0000;
        s.bw_lp = 0.0;
        s.damp_l = 0.0;
        s.damp_r = 0.0;
        s.tail_l = 0.0;
        s.tail_r = 0.0;
        s.prev_l = 0.0;
        s.prev_r = 0.0;
        s.aa_in_z1 = 0.0;
        s.aa_in_z2 = 0.0;
        s.aa_ol_z1 = 0.0;
        s.aa_ol_z2 = 0.0;
        s.aa_or_z1 = 0.0;
        s.aa_or_z2 = 0.0;
        s.shim_ph = [0, 0x4000_0000];
        s.shim_lp = [[0.0; 2]; 2];
        s.shim_hx = [0.0; 2];
        s.shim_hy = [0.0; 2];
        s.shim_hx2 = [0.0; 2];
        s.shim_hy2 = [0.0; 2];
        s.shim_wr = 0;
        s.shim_iv = 0xFF;
        s.mode = mode;
    }

    /// One 48-sample block. `shimmer` (0..1, how much of the feedback is pitch-shifted) and
    /// `interval` (`ToneCfg::shimmer_interval`) only count for the Shimmer Plate: a share of each
    /// half's tail, low-passed, shifted and high-passed, is added to what goes round again, so the
    /// tail climbs (or falls) by the interval as it decays.
    #[allow(clippy::too_many_arguments)]
    pub fn block(
        &mut self,
        mode: PlateMode,
        input: &[f32; 48],
        out_l: &mut [f32; 48],
        out_r: &mut [f32; 48],
        decay: f32,
        damping: f32,
        shimmer: f32,
        interval: u8,
    ) {
        if self.s.mode != mode {
            self.setup(mode);
        }
        let s = &mut self.s;
        let fast = &mut self.fast[..];
        let slow = &mut self.slow[..];
        let shim = mode == PlateMode::Shimmer;
        if shim && s.shim_iv != interval & 3 {
            let iv = interval & 3;
            for (inc, ratio) in s.shim_inc.iter_mut().zip(SHIM_RATIO[iv as usize]) {
                *inc = ((1.0 - ratio) * (4_294_967_296.0 / SHIM_GRAIN)) as i32;
            }
            s.shim_iv = iv;
        }
        let amt = shimmer * SHIM_MAX;
        let (ring_l, ring_r) = self.shim.split_at_mut(SHIM_N);
        let dec = s.dec_lo + decay * s.dec_span;
        let damp = s.damp_lo + damping * s.damp_span;
        let dd2 = (dec + 0.15).clamp(0.25, 0.5);
        let (g1, g2, bw, exc) = (s.in_g1, s.in_g2, s.bw, s.mod_exc);
        let out_scale = 0.6 * s.out_g;
        let (mut bw_lp, mut dl, mut dr) = (s.bw_lp, s.damp_l, s.damp_r);
        let (mut tl, mut tr, mut pl, mut pr) = (s.tail_l, s.tail_r, s.prev_l, s.prev_r);
        let (mut iz1, mut iz2) = (s.aa_in_z1, s.aa_in_z2);
        let (mut olz1, mut olz2) = (s.aa_ol_z1, s.aa_ol_z2);
        let (mut orz1, mut orz2) = (s.aa_or_z1, s.aa_or_z2);
        let (mut lfo1, mut lfo3) = (s.lfo1, s.lfo3);

        for j in 0..24 {
            let _ = aa_step(input[2 * j], &mut iz1, &mut iz2);
            let x_aa = aa_step(input[2 * j + 1], &mut iz1, &mut iz2);
            bw_lp += bw * (x_aa - bw_lp);
            let mut x = s.in_ap[0].allpass(fast, bw_lp, g1);
            x = s.in_ap[1].allpass(fast, x, g1);
            x = s.in_ap[2].allpass(fast, x, g2);
            x = s.in_ap[3].allpass(fast, x, g2);

            let (mut fl, mut fr) = (tl, tr);
            if shim {
                let lp = &mut s.shim_lp;
                lp[0][0] += SHIM_LP * (tl - lp[0][0]);
                lp[0][1] += SHIM_LP * (lp[0][0] - lp[0][1]);
                lp[1][0] += SHIM_LP * (tr - lp[1][0]);
                lp[1][1] += SHIM_LP * (lp[1][0] - lp[1][1]);
                let sl = shim_step(ring_l, s.shim_wr, &mut s.shim_ph[0], s.shim_inc[0], lp[0][1]);
                let sr = shim_step(ring_r, s.shim_wr, &mut s.shim_ph[1], s.shim_inc[1], lp[1][1]);
                s.shim_wr = s.shim_wr.wrapping_add(1) & SHIM_MASK;
                s.shim_hy[0] = SHIM_HP * (s.shim_hy[0] + sl - s.shim_hx[0]);
                s.shim_hx[0] = sl;
                s.shim_hy[1] = SHIM_HP * (s.shim_hy[1] + sr - s.shim_hx[1]);
                s.shim_hx[1] = sr;
                for h in 0..2 {
                    s.shim_hy2[h] = SHIM_HP * (s.shim_hy2[h] + s.shim_hy[h] - s.shim_hx2[h]);
                    s.shim_hx2[h] = s.shim_hy[h];
                }
                fl += amt * s.shim_hy2[0];
                fr += amt * s.shim_hy2[1];
            }
            let a = x + dec * fr;
            let b = x + dec * fl;
            let a = s.ap1.allpass_mod(fast, a, -0.70, s.mod_base1 + exc * lfo_sin_approx(lfo1));
            let b = s.ap3.allpass_mod(fast, b, -0.70, s.mod_base3 + exc * lfo_sin_approx(lfo3));
            lfo1 = lfo1.wrapping_add(s.lfo1_inc);
            lfo3 = lfo3.wrapping_add(s.lfo3_inc);
            let a = s.d1.delay(slow, a);
            let b = s.d3.delay(slow, b);
            dl += (1.0 - damp) * (a - dl);
            dr += (1.0 - damp) * (b - dr);
            let a = s.ap2.allpass(fast, dl * dec, dd2);
            let b = s.ap4.allpass(fast, dr * dec, dd2);
            tl = s.d2.delay(slow, a);
            tr = s.d4.delay(fast, b);

            let (lt, rt) = (&s.tap_l, &s.tap_r);
            let yl = (s.d3.tap(slow, lt[0]) + s.d3.tap(slow, lt[1]) - s.ap4.tap(fast, lt[2])
                + s.d4.tap(fast, lt[3]) - s.d1.tap(slow, lt[4]) - s.ap2.tap(fast, lt[5])
                - s.d2.tap(slow, lt[6]))
                * out_scale;
            let yr = (s.d1.tap(slow, rt[0]) + s.d1.tap(slow, rt[1]) - s.ap2.tap(fast, rt[2])
                + s.d2.tap(slow, rt[3]) - s.d3.tap(slow, rt[4]) - s.ap4.tap(fast, rt[5])
                - s.d4.tap(fast, rt[6]))
                * out_scale;

            out_l[2 * j] = aa_step(0.5 * (pl + yl), &mut olz1, &mut olz2);
            out_r[2 * j] = aa_step(0.5 * (pr + yr), &mut orz1, &mut orz2);
            out_l[2 * j + 1] = aa_step(yl, &mut olz1, &mut olz2);
            out_r[2 * j + 1] = aa_step(yr, &mut orz1, &mut orz2);
            pl = yl;
            pr = yr;
        }
        s.bw_lp = bw_lp;
        s.damp_l = dl;
        s.damp_r = dr;
        s.tail_l = tl;
        s.tail_r = tr;
        s.prev_l = pl;
        s.prev_r = pr;
        s.aa_in_z1 = iz1;
        s.aa_in_z2 = iz2;
        s.aa_ol_z1 = olz1;
        s.aa_ol_z2 = olz2;
        s.aa_or_z1 = orz1;
        s.aa_or_z2 = orz2;
        s.lfo1 = lfo1;
        s.lfo3 = lfo3;
    }
}
