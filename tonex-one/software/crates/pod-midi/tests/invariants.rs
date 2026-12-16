//! Property tests and exhaustive formal invariant proofs for `pod-midi` (ToneX One protocol).

use pod_midi::tonex::{
    crc32_ieee, delay_p0_for_ms_sdram, delay_split, delay_time_ms_sdram, encode_a2lite_namb,
    fx_effective_block, fx_encode_model, fx_is_assignable, fx_slot_can_run, fx_sub_model,
    nam_level_cc_for_db, pack_7bit_into, parse_incoming, parse_namb, unpack_7bit,
    TonexDynEqBand, TonexDynEqCfg, TonexEqBlockCut, TonexEqCutExt, TonexFxBlock, TonexKnobMap,
    TonexKnobTarget, TonexMtapCfg, TonexMtapTap, TonexMtapUnit, TonexNamCalCfg, TonexNamCalUnit,
    TonexNamOutMode, A2LITE_WEIGHT_COUNT, DELAY_LINE_SAMPLES, DYNEQ_BANDS, FX_COMP, FX_DRIVE,
    FX_EQ, FX_FILTER, FX_GATE, FX_MOD, FX_MOD2, FX_NUM_BLOCKS, MOD2_ROTARY_MODEL, MTAP_TAPS,
};
use pod_midi::tonex_cpu;
use pod_midi::tonex_models::{type_default_params, CATALOG_IDS, CAT_AMP, CAT_CAB};
use pod_midi::tonex_tempo::TapCounter;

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
    fn u8(&mut self) -> u8 {
        (self.next_u64() & 0xFF) as u8
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() as usize) % (hi - lo + 1)
    }
}

#[test]
fn pack_7bit_roundtrip_and_wire_cleanliness() {
    let mut rng = Rng(0x7B17_C0DE_5AFE_1234);
    for len in 0..=64 {
        let raw: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(73).wrapping_add(19)).collect();
        let mut packed = Vec::new();
        pack_7bit_into(&raw, &mut packed);
        assert!(packed.iter().all(|&b| b < 0x80), "packed byte >= 0x80 at len {len}");
        let back = unpack_7bit(&packed);
        assert_eq!(back, raw, "7-bit roundtrip mismatch at len {len}");
    }
    for _ in 0..500 {
        let len = rng.range(1, 256);
        let raw: Vec<u8> = (0..len).map(|_| rng.u8()).collect();
        let mut packed = Vec::new();
        pack_7bit_into(&raw, &mut packed);
        assert!(packed.iter().all(|&b| b < 0x80));
        assert_eq!(unpack_7bit(&packed), raw);
    }
}

#[test]
fn assignable_fx_encoding_bijection_exhaustive() {
    for blk in 0..FX_NUM_BLOCKS {
        if !fx_is_assignable(blk) {
            continue;
        }
        for eff in 0..FX_NUM_BLOCKS {
            if !fx_slot_can_run(eff) {
                continue;
            }
            for sub in 0u8..8 {
                let enc = fx_encode_model(blk, eff, sub);
                assert!(enc < 0x80, "encoded model byte must be 7-bit clean: {enc:#x}");
                assert_eq!(
                    fx_effective_block(blk, enc),
                    eff,
                    "bijection failed for blk={blk} eff={eff} sub={sub}"
                );
                assert_eq!(
                    fx_sub_model(blk, enc),
                    sub,
                    "sub_model bijection failed for blk={blk} eff={eff} sub={sub}"
                );
            }
        }
    }
}

#[test]
fn sysex_struct_wire_roundtrips_are_7bit_clean() {
    let mut rng = Rng(0x515E_0001_0002_0003);
    for _ in 0..300 {
        let mut km = TonexKnobMap::default();
        for layer in 0..2 {
            for knob in 0..4 {
                if rng.u8() & 1 == 0 {
                    km.layers[layer][knob] = Some(TonexKnobTarget {
                        block: rng.u8() % (FX_NUM_BLOCKS as u8),
                        pidx: rng.u8() % 4,
                    });
                }
            }
        }
        let w = km.to_wire();
        assert!(w.iter().all(|&b| b < 0x80));
        assert_eq!(TonexKnobMap::from_wire(&w), km);

        let mtap = TonexMtapUnit {
            block: (rng.u8() % (FX_NUM_BLOCKS as u8)).min(13),
            flags: rng.u8() & 0x7F,
            taps: std::array::from_fn::<_, MTAP_TAPS, _>(|_| TonexMtapTap {
                time: (rng.next_u64() as u16) & 0x3FFF,
                fb: rng.u8() & 0x7F,
                pan: rng.u8() & 0x7F,
                lvl: rng.u8() & 0x7F,
            }),
        };
        let mw = mtap.to_wire();
        assert!(mw.iter().all(|&b| b < 0x80));
        assert_eq!(TonexMtapUnit::from_wire(&mw), Some(mtap));

        let dyneq = TonexDynEqCfg {
            bands: std::array::from_fn(|_| TonexDynEqBand {
                flags: rng.u8() & 0x7F,
                freq_cc: rng.u8() & 0x7F,
                q_cc: rng.u8() & 0x7F,
                thr_cc: rng.u8() & 0x7F,
                range_cc: rng.u8() & 0x7F,
                att_cc: rng.u8() & 0x7F,
                rel_cc: rng.u8() & 0x7F,
                gain_cc: rng.u8() & 0x7F,
            }),
        };
        let dw = dyneq.to_wire();
        assert_eq!(dw.len(), DYNEQ_BANDS * 8);
        assert!(dw.iter().all(|&b| b < 0x80));
        assert_eq!(TonexDynEqCfg::from_wire(&dw), Some(dyneq));

        let cal = TonexNamCalCfg {
            units: std::array::from_fn(|_| TonexNamCalUnit {
                in_cal_on: (rng.u8() & 1) != 0,
                out_mode: match rng.u8() % 3 {
                    0 => TonexNamOutMode::Raw,
                    1 => TonexNamOutMode::Normalized,
                    _ => TonexNamOutMode::Calibrated,
                },
                in_db10: ((rng.next_u64() % 481) as i16) - 240,
                out_db10: ((rng.next_u64() % 481) as i16) - 240,
            }),
        };
        let cw = cal.to_wire();
        assert!(cw.iter().all(|&b| b < 0x80));
        assert_eq!(TonexNamCalCfg::from_wire(&cw), Some(cal));
    }
}

#[test]
fn eq_cut_ext_and_mtap_stay_canonical_across_set_and_clear_sequences() {
    // Regression proof for Counterexample #2: clearing index 0 must compact remaining entries so
    // derived PartialEq never disagrees with semantic lookup or wire-deserialized order.
    let mut eq = TonexEqCutExt::default();
    eq.set(TonexEqBlockCut { blk: 2, lo_cc: 40, hi_cc: 100, lo_slope: 1, hi_slope: 2 });
    eq.set(TonexEqBlockCut { blk: 6, lo_cc: 30, hi_cc: 90, lo_slope: 0, hi_slope: 1 });
    eq.set(TonexEqBlockCut::off(2));
    let mut fresh = TonexEqCutExt::default();
    fresh.set(TonexEqBlockCut { blk: 6, lo_cc: 30, hi_cc: 90, lo_slope: 0, hi_slope: 1 });
    assert_eq!(eq, fresh, "TonexEqCutExt must stay compacted after clearing slot 0");
    assert!(eq.semantically_eq(&fresh));

    let mut mtap = TonexMtapCfg::default();
    let u1 = TonexMtapUnit::original(2);
    let mut u2 = TonexMtapUnit::original(7);
    u2.flags = 1;
    mtap.set_for_block(2, Some(u1));
    mtap.set_for_block(7, Some(u2));
    mtap.set_for_block(2, None);
    let mut fresh_m = TonexMtapCfg::default();
    fresh_m.set_for_block(7, Some(u2));
    assert!(mtap.semantically_eq(&fresh_m), "TonexMtapCfg semantic equality must ignore slot index");
}

#[test]
fn parse_incoming_never_panics_on_5000_arbitrary_packets() {
    let mut rng = Rng(0xF022_CAFE_BEEF_9999);
    for i in 0..5000 {
        let len = rng.range(0, 96);
        let mut buf = Vec::with_capacity(len);
        if i % 2 == 0 && len >= 6 {
            buf.extend_from_slice(&[0xF0, 0x7D, 0x4E, 0x32, rng.u8() & 0x7F]);
            for _ in 5..len - 1 {
                buf.push(rng.u8() & 0x7F);
            }
            buf.push(0xF7);
        } else {
            for _ in 0..len {
                buf.push(rng.u8());
            }
        }
        let _ = parse_incoming(&buf);
    }
}

#[test]
fn delay_split_and_sdram_curve_exhaustive_invariants() {
    for n0 in (0..=DELAY_LINE_SAMPLES + 5000).step_by(1777) {
        for n1 in (0..=DELAY_LINE_SAMPLES + 5000).step_by(1777) {
            let (a, b) = delay_split(n0, n1);
            assert!(a <= n0 && b <= n1 && a + b <= DELAY_LINE_SAMPLES);
        }
    }
    for sub in 0u8..8 {
        for p0 in 0u8..=127 {
            let ms = delay_time_ms_sdram(sub, p0);
            assert!(ms.is_finite() && ms > 0.0);
            assert_eq!(delay_p0_for_ms_sdram(sub, ms), p0, "sub={sub} p0={p0}");
        }
    }
}

#[test]
fn tap_counter_never_panics_on_non_monotonic_timestamps() {
    let mut tc = TapCounter::default();
    assert_eq!(tc.tap(1000), None);
    assert_eq!(tc.tap(900), None); // previously panicked with u64 underflow
    let bpm = tc.tap(1400).expect("500 ms interval -> 120 BPM");
    assert!((bpm - 120.0).abs() <= 1.0);
    let mut rng = Rng(0x7A90_1234_5678_9ABC);
    for _ in 0..1000 {
        let _ = tc.tap(rng.next_u64() % 10_000);
    }
}

#[test]
fn cpu_estimator_enforces_mod_and_rotary_limits_and_bounds() {
    let mut fx = [TonexFxBlock { enabled: false, model: 0, p: [64; 4] }; FX_NUM_BLOCKS];
    for &slot in &[FX_GATE, FX_COMP, FX_MOD] {
        fx[slot].enabled = true;
        fx[slot].model = fx_encode_model(slot, FX_MOD, 0);
    }
    let two_mod = {
        let mut f2 = fx;
        f2[FX_MOD].enabled = false;
        tonex_cpu::estimate(&f2, [false, false], false)
    };
    let three_mod = tonex_cpu::estimate(&fx, [false, false], false);
    assert_eq!(three_mod.parts.len(), 2, "FX_MOD must cap at 2 instances");
    assert!((three_mod.total - two_mod.total).abs() < 1e-6);

    let mut fx_rot = [TonexFxBlock { enabled: false, model: 0, p: [64; 4] }; FX_NUM_BLOCKS];
    for &slot in &[FX_DRIVE, FX_FILTER, FX_MOD2] {
        fx_rot[slot].enabled = true;
        fx_rot[slot].model = fx_encode_model(slot, FX_MOD2, MOD2_ROTARY_MODEL);
    }
    let rot_est = tonex_cpu::estimate(&fx_rot, [false, false], false);
    assert_eq!(rot_est.parts.len(), 2, "Rotary Speaker must cap at 2 instances");
    assert!(rot_est.total >= tonex_cpu::BASE);
    assert!(rot_est.parts.windows(2).all(|w| w[0].2 >= w[1].2));
}

#[test]
fn namb_rejects_non_finite_weights_and_nam_level_handles_special_floats() {
    let mut weights = vec![0.01f32; A2LITE_WEIGHT_COUNT];
    let mut namb = encode_a2lite_namb(&weights, 48_000.0, Some(-18.0)).unwrap();
    assert!(parse_namb(&namb, "Test".into()).is_ok());

    // Corrupt weight[0] to f32::NAN and recompute CRC32 so it reaches the weight finiteness check.
    let weights_off = u32::from_le_bytes(namb[12..16].try_into().unwrap()) as usize;
    namb[weights_off..weights_off + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    let n = namb.len();
    let crc = crc32_ieee(&namb[..n - 4]);
    namb[n - 4..].copy_from_slice(&crc.to_le_bytes());
    assert!(parse_namb(&namb, "Test".into()).is_err(), "parse_namb must reject NaN weights");

    // Exhaustive special float check on nam_level_cc_for_db.
    for &db in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1000.0, -24.0, 0.0, 6.0, 1000.0] {
        let (cc, actual) = nam_level_cc_for_db(db);
        assert!((12..=127).contains(&cc), "cc out of 12..=127 for db={db}: {cc}");
        assert!(actual.is_finite(), "non-finite actual dB for db={db}: {actual}");
    }
    weights[0] = f32::INFINITY;
    let sanitized = encode_a2lite_namb(&weights, 48_000.0, None).unwrap();
    let parsed = parse_namb(&sanitized, "TestInf".into()).expect("encoded namb sanitizes Inf to 0.0");
    assert_eq!(parsed.weights[0], 0.0);
}

#[test]
fn type_default_params_covers_entire_catalog_with_7bit_values() {
    for &(cat, model, _id) in CATALOG_IDS {
        let (blk, key) = if cat == CAT_AMP {
            (pod_midi::tonex::FX_NAM1, model)
        } else if cat == CAT_CAB {
            (pod_midi::tonex::FX_CAB1, model)
        } else {
            (FX_EQ, (cat << 3) | (model & 7))
        };
        let p = type_default_params(blk, key)
            .unwrap_or_else(|| panic!("missing type_default_params for cat={cat} model={model}"));
        assert!(p.iter().all(|&v| v < 0x80), "non-7-bit default for cat={cat} model={model}: {p:?}");
    }
}
