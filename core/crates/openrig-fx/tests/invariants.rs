//! Property tests and bounded/exhaustive invariant proofs for `openrig-fx`.

use openrig_fx::chain::{Chain, ChainBlock};
use openrig_fx::engine::spectrum::{analyze_64_bands, analyze_64_bands_pair, FFT_N};
use openrig_fx::engine::ChainEngine;
use openrig_fx::math::{db_to_lin_approx, fast_exp2, fast_log2, fast_tanh, lin_to_db_approx, BLOCK};

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn f32_signed(&mut self, scale: f32) -> f32 {
        let u = (self.next_u64() >> 40) as f32 / ((1u64 << 24) as f32);
        (u * 2.0 - 1.0) * scale
    }
}

#[test]
fn fast_math_helpers_are_total_panic_free_and_respect_contracts() {
    let specials = [
        0.0f32,
        -0.0,
        -1.0,
        -1e-30,
        1e-40,
        f32::MIN_POSITIVE,
        1.0,
        122.9,
        123.0,
        127.0,
        1e12,
        -1e12,
        f32::MAX,
        f32::MIN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for &x in &specials {
        let e = fast_exp2(x);
        assert!(e.is_finite() && e >= 0.0, "fast_exp2({x}) invalid: {e}");

        let l = fast_log2(x);
        assert!(l.is_finite(), "fast_log2({x}) non-finite: {l}");
        if !(x > 0.0) {
            assert_eq!(l, -127.0, "fast_log2({x}) must return -127.0 for x <= 0 / NaN");
        }

        let t = fast_tanh(x);
        if !x.is_nan() {
            assert!(t.is_finite() && (-1.0..=1.0).contains(&t), "fast_tanh({x}) = {t}");
        }

        let d2l = db_to_lin_approx(x);
        assert!(d2l.is_finite() && d2l >= 0.0, "db_to_lin_approx({x}) = {d2l}");
        let l2d = lin_to_db_approx(x);
        assert!(l2d.is_finite(), "lin_to_db_approx({x}) = {l2d}");
    }

    // Accuracy + monotonicity over the audio operating range.
    let mut prev_e = fast_exp2(-40.0);
    for i in -4000..=4000 {
        let p = i as f32 * 0.01;
        let e = fast_exp2(p);
        assert!(e >= prev_e, "fast_exp2 not monotone at {p}");
        prev_e = e;
        if p.abs() <= 20.0 {
            let exact = 2.0_f64.powf(p as f64);
            let rel = ((e as f64 - exact) / exact).abs();
            assert!(rel < 1e-3, "fast_exp2({p}) rel error {rel}");
        }
    }
}

#[test]
fn spectrum_pair_hermitian_fft_matches_two_single_ffts() {
    let mut rng = Rng(0x1337_5AFE_9900_1122);
    for _ in 0..32 {
        let mut a = [0.0f32; FFT_N];
        let mut b = [0.0f32; FFT_N];
        let f1 = 60.0 + (rng.next_u64() % 4000) as f32;
        let f2 = 120.0 + (rng.next_u64() % 6000) as f32;
        for i in 0..FFT_N {
            let t = i as f32 / 48_000.0;
            a[i] = 0.5 * (std::f32::consts::TAU * f1 * t).sin() + rng.f32_signed(0.05);
            b[i] = 0.4 * (std::f32::consts::TAU * f2 * t).cos() + rng.f32_signed(0.05);
        }
        let ref_a = analyze_64_bands(&a);
        let ref_b = analyze_64_bands(&b);
        let (got_a, got_b) = analyze_64_bands_pair(&a, &b);
        for k in 0..64 {
            let tol_a = if ref_a[k] > -60.0 { 1e-3 } else { 0.05 };
            let tol_b = if ref_b[k] > -60.0 { 1e-3 } else { 0.05 };
            assert!(
                (got_a[k] - ref_a[k]).abs() < tol_a,
                "band {k} A mismatch: got {} ref {}",
                got_a[k],
                ref_a[k]
            );
            assert!(
                (got_b[k] - ref_b[k]).abs() < tol_b,
                "band {k} B mismatch: got {} ref {}",
                got_b[k],
                ref_b[k]
            );
        }
    }
}

#[test]
fn chain_json_roundtrip_and_engine_nan_self_healing() {
    let mut chain = Chain::default();
    chain.name = "Invariant Rig".into();
    chain.bpm = Some(132.5);
    chain.volume = 80;
    let b1 = ChainBlock::new(1, "gate.noise_gate", [40, 50, 60, 10]);
    let b2 = ChainBlock::new(2, "drive.screamer", [90, 70, 80, 64]);
    let b3 = ChainBlock::new(3, "delay.digital", [64, 55, 50, 40]);
    let b4 = ChainBlock::new(4, "reverb.plate", [60, 50, 45, 70]);
    chain.blocks = vec![b1, b2, b3, b4];

    let json = chain.to_json();
    let back = Chain::from_json(&json).expect("deserialize chain");
    assert_eq!(back, chain);

    let (mut engine, handle) = ChainEngine::new();
    let resolve = |id: &str| openrig_fx::catalog::model(id).map(|m| (m.family, m.sub));
    handle.set_chain(&chain, &resolve);
    let mut in_l = [0.0f32; BLOCK];
    let mut in_r = [0.0f32; BLOCK];
    let mut out_l = [0.0f32; BLOCK];
    let mut out_r = [0.0f32; BLOCK];

    // Feed normal audio, then inject NaN/Inf/extreme spikes, then normal audio again.
    for blk in 0..40 {
        for i in 0..BLOCK {
            if blk == 10 && i == 7 {
                in_l[i] = f32::NAN;
                in_r[i] = f32::INFINITY;
            } else if blk == 15 {
                in_l[i] = 1e20;
                in_r[i] = -1e20;
            } else {
                let s = ((blk * BLOCK + i) as f32 * 0.05).sin() * 0.3;
                in_l[i] = s;
                in_r[i] = s;
            }
        }
        engine.process_block(&in_l, &in_r, &mut out_l, &mut out_r);
        for i in 0..BLOCK {
            assert!(out_l[i].is_finite() && out_r[i].is_finite(), "non-finite at blk={blk} i={i}");
            assert!(
                out_l[i].abs() <= 1.0001 && out_r[i].abs() <= 1.0001,
                "out of [-1, 1] at blk={blk} i={i}: ({}, {})",
                out_l[i],
                out_r[i]
            );
        }
    }
}
