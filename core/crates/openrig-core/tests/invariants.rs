//! Property tests and exhaustive invariant proofs for `openrig-core`.

use openrig_core::store::{sha256_bytes, write_atomic};
use openrig_core::updater::compare_semver_str;
use openrig_core::views::eq_panel::{
    db_to_gain_cc, eval_total_mag_db, freq_cc_to_hz, gain_cc_to_db, high_cut_hz, hz_to_freq_cc,
    low_cut_hz, CutSlope, EqBandCfg, EqPanelMode, MultiBandEqCfg, EQ_FLAG_VALID, EQ_MAX_BANDS,
};
use std::cmp::Ordering;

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
}

#[test]
fn eq_cut_hz_exhaustive_over_all_u8_values() {
    // Exhaustive proof over all 256 u8 inputs for low_cut_hz and high_cut_hz.
    assert_eq!(low_cut_hz(0), None);
    assert_eq!(low_cut_hz(0x80), None, "high bit must be masked before checking LOW_CUT_OFF");
    let mut prev = 0.0f32;
    for cc in 1u8..=127 {
        let hz = low_cut_hz(cc).expect("1..=127 must be Some");
        assert!(hz > prev && (20.0..=600.01).contains(&hz), "low_cut_hz({cc}) = {hz}");
        assert_eq!(low_cut_hz(cc | 0x80), Some(hz));
        prev = hz;
    }

    let mut prev_hi = 0.0f32;
    for cc in 0u8..=126 {
        let hz = high_cut_hz(cc).expect("0..=126 must be Some");
        assert!(hz > prev_hi && (1500.0..=20_000.01).contains(&hz), "high_cut_hz({cc}) = {hz}");
        prev_hi = hz;
    }
    for cc in 127u8..=255 {
        assert_eq!(high_cut_hz(cc), None, "high_cut_hz({cc}) must be None");
    }
}

#[test]
fn eq_32byte_wire_roundtrip_and_7bit_cleanliness() {
    let mut rng = Rng(0xE0_1234_5678_9ABC);
    for _ in 0..1000 {
        let mut cfg = MultiBandEqCfg::default();
        for b in &mut cfg.bands {
            *b = EqBandCfg {
                freq_cc: rng.u8() & 0x7F,
                gain_cc: rng.u8() & 0x7F,
                q_cc: rng.u8() & 0x7F,
            };
        }
        cfg.level_cc = rng.u8() & 0x7F;
        cfg.flags = (rng.u8() & 0x7F) | EQ_FLAG_VALID;
        let bytes = cfg.to_bytes();
        assert!(bytes.iter().all(|&b| b < 0x80), "EQ wire payload must be 7-bit clean");
        assert_ne!(bytes[31] & EQ_FLAG_VALID, 0);
        let back = MultiBandEqCfg::from_bytes(&bytes);
        assert_eq!(back.bands, cfg.bands);
        assert_eq!(back.level_cc, cfg.level_cc);
        assert_eq!(back.flags, cfg.flags);
    }

    // Monotone near-inverses on CC curves.
    assert_eq!(db_to_gain_cc(0.0), 64);
    assert!((gain_cc_to_db(64)).abs() < 0.15);
    for cc in 0u8..=127 {
        let f = freq_cc_to_hz(cc);
        assert!(hz_to_freq_cc(f).abs_diff(cc) <= 1);
    }
}

#[test]
fn eval_total_mag_db_includes_low_and_high_cuts() {
    let mut cfg = MultiBandEqCfg::default();
    for i in 0..EQ_MAX_BANDS {
        cfg.bands[i].gain_cc = 64;
    }
    cfg.level_cc = 64;
    cfg.low_cut_cc = 100; // ~290 Hz
    cfg.high_cut_cc = 40; // ~3.4 kHz
    for slope in CutSlope::ALL {
        cfg.low_cut_slope = slope.to_bits();
        cfg.high_cut_slope = slope.to_bits();
        let low_db = eval_total_mag_db(&cfg, EqPanelMode::Parametric5, 30.0);
        let mid_db = eval_total_mag_db(&cfg, EqPanelMode::Parametric5, 1000.0);
        let high_db = eval_total_mag_db(&cfg, EqPanelMode::Parametric5, 16_000.0);
        assert!(low_db < mid_db - 6.0, "slope {slope:?}: low {low_db} vs mid {mid_db}");
        assert!(high_db < mid_db - 6.0, "slope {slope:?}: high {high_db} vs mid {mid_db}");
    }
}

#[test]
fn semver_total_order_axioms() {
    let versions = [
        "0.0.1",
        "0.1.0-alpha",
        "0.1.0-alpha.1",
        "0.1.0-beta",
        "0.1.0",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
        "1.0.0+build.1",
        "1.4.99",
        "1.5.0",
        "1.5.7",
        "2.0.0-t000",
        "2.0.0-t009",
        "2.0.0-t010",
        "2.0.0",
        "2.0.1",
        "10.0.0",
    ];
    for &a in &versions {
        assert_eq!(compare_semver_str(a, a), Some(Ordering::Equal), "reflexive {a}");
        for &b in &versions {
            let ab = compare_semver_str(a, b).expect("valid semver");
            let ba = compare_semver_str(b, a).expect("valid semver");
            assert_eq!(ab, ba.reverse(), "antisymmetric {a} vs {b}");
            for &c in &versions {
                let bc = compare_semver_str(b, c).expect("valid semver");
                let ac = compare_semver_str(a, c).expect("valid semver");
                if ab == Ordering::Less && bc == Ordering::Less {
                    assert_eq!(ac, Ordering::Less, "transitive {a} < {b} < {c}");
                }
            }
        }
    }
    assert_eq!(compare_semver_str("1.0.0", "1.0.0+build.1"), Some(Ordering::Equal));
    assert_eq!(compare_semver_str("2.0.0-t010", "2.0.0"), Some(Ordering::Less));
}

#[test]
fn streaming_sha256_matches_fips_vectors_and_all_block_boundaries() {
    let hex = |d: [u8; 32]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(
        hex(sha256_bytes(b"")),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(sha256_bytes(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex(sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    // 55, 56, 63, 64, 119, 120, 128 byte padding edge cases: distinct inputs -> distinct digests.
    let mut seen = std::collections::HashSet::new();
    for len in 0..=140usize {
        let buf: Vec<u8> = (0..len).map(|i| (i * 31 + 7) as u8).collect();
        assert!(seen.insert(sha256_bytes(&buf)), "collision at len {len}");
    }
}

#[test]
fn write_atomic_does_not_collide_on_shared_stem() {
    let dir = std::env::temp_dir().join(format!("openrig_atomic_inv_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p1 = dir.join("preset.json");
    let p2 = dir.join("preset.bin");
    write_atomic(&p1, b"json-payload").unwrap();
    write_atomic(&p2, b"bin-payload").unwrap();
    assert_eq!(std::fs::read(&p1).unwrap(), b"json-payload");
    assert_eq!(std::fs::read(&p2).unwrap(), b"bin-payload");
    let _ = std::fs::remove_dir_all(&dir);
}
