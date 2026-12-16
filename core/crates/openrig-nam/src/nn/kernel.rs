//! Inner loops of the matrix products, specialised on the output width.
//!
//! NAM layers are narrow (1 to 16 channels typically), so the fastest shape is to keep one
//! output column in a fixed-size accumulator array (which LLVM keeps in SIMD registers) and
//! stream input columns through it. [`by_width!`] picks a monomorphised kernel for the common
//! widths and falls back to slice loops otherwise.

/// `acc += W x`, `W` input-major with `O` outputs (`wt[j * O + o]`).
#[inline(always)]
pub(crate) fn mac<const O: usize>(acc: &mut [f32; O], wt: &[f32], x: &[f32]) {
    for (w, &xj) in wt.as_chunks::<O>().0.iter().zip(x) {
        for o in 0..O {
            acc[o] += w[o] * xj;
        }
    }
}

/// 4-frame register-tiled `acc_k += W x_k` (`k = 0..4`): loads each weight vector `w` once
/// and accumulates across 4 frames simultaneously (4x less weight memory bandwidth and breaks
/// FMA latency chains on narrow widths).
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn mac4<const O: usize>(
    a0: &mut [f32; O],
    a1: &mut [f32; O],
    a2: &mut [f32; O],
    a3: &mut [f32; O],
    wt: &[f32],
    x0: &[f32],
    x1: &[f32],
    x2: &[f32],
    x3: &[f32],
) {
    let w_chunks = wt.as_chunks::<O>().0;
    let n = w_chunks.len().min(x0.len()).min(x1.len()).min(x2.len()).min(x3.len());
    for j in 0..n {
        let w = &w_chunks[j];
        let (v0, v1, v2, v3) = (x0[j], x1[j], x2[j], x3[j]);
        for o in 0..O {
            let wo = w[o];
            a0[o] += wo * v0;
            a1[o] += wo * v1;
            a2[o] += wo * v2;
            a3[o] += wo * v3;
        }
    }
}

/// [`mac`] for any width (`acc.len()` outputs).
#[inline(always)]
pub(crate) fn mac_dyn(acc: &mut [f32], wt: &[f32], x: &[f32]) {
    let o = acc.len();
    for (w, &xj) in wt.chunks_exact(o).zip(x) {
        for (a, &w) in acc.iter_mut().zip(w) {
            *a += w * xj;
        }
    }
}

/// `by_width!(width, O => fixed_expr, dynamic_expr)`: evaluates `fixed_expr` with a
/// `const O: usize` equal to `width` when it is a common layer width, `dynamic_expr` otherwise.
macro_rules! by_width {
    ($w:expr, $O:ident => $fixed:expr, $dynamic:expr) => {
        match $w {
            1 => {
                const $O: usize = 1;
                $fixed
            }
            2 => {
                const $O: usize = 2;
                $fixed
            }
            3 => {
                const $O: usize = 3;
                $fixed
            }
            4 => {
                const $O: usize = 4;
                $fixed
            }
            6 => {
                const $O: usize = 6;
                $fixed
            }
            8 => {
                const $O: usize = 8;
                $fixed
            }
            10 => {
                const $O: usize = 10;
                $fixed
            }
            12 => {
                const $O: usize = 12;
                $fixed
            }
            14 => {
                const $O: usize = 14;
                $fixed
            }
            16 => {
                const $O: usize = 16;
                $fixed
            }
            20 => {
                const $O: usize = 20;
                $fixed
            }
            24 => {
                const $O: usize = 24;
                $fixed
            }
            32 => {
                const $O: usize = 32;
                $fixed
            }
            48 => {
                const $O: usize = 48;
                $fixed
            }
            64 => {
                const $O: usize = 64;
                $fixed
            }
            _ => $dynamic,
        }
    };
}
pub(crate) use by_width;
