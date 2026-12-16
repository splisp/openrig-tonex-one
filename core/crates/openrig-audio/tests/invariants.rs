//! Property tests and bounded/exhaustive invariant proofs for `openrig-audio`.

use openrig_audio::convert::{
    db_to_linear, decode_capture_buffer, encode_render_buffer, SampleFormat, StreamFormat,
};
use openrig_audio::ringbuf::spsc_ring;
use openrig_audio::ChannelMix;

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
    fn usize_range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() as usize) % (hi - lo + 1)
    }
    fn f32_signed(&mut self, scale: f32) -> f32 {
        let u = (self.next_u64() >> 40) as f32 / ((1u64 << 24) as f32);
        (u * 2.0 - 1.0) * scale
    }
}

#[test]
fn ringbuf_capacity_is_always_power_of_two_at_least_64() {
    for req in 0..=4096 {
        let (p, c) = spsc_ring::<u32>(req);
        let cap = p.capacity();
        assert_eq!(cap, c.capacity());
        assert!(cap >= 64 && cap >= req);
        assert!(cap.is_power_of_two());
    }
}

#[test]
fn ringbuf_fifo_and_batch_invariants_over_randomized_sequences() {
    let mut rng = Rng(0xA1B2_C3D4_E5F6_0718);
    for &min_cap in &[64usize, 128, 256] {
        let (mut prod, mut cons) = spsc_ring::<u64>(min_cap);
        let cap = prod.capacity();
        let mut model = std::collections::VecDeque::<u64>::new();
        let mut next_val = 0u64;

        for step in 0..2000 {
            assert_eq!(prod.len(), model.len());
            assert_eq!(cons.len(), model.len());
            assert_eq!(prod.available_write(), cap - model.len());

            match rng.next_u64() % 4 {
                0 => {
                    let k = rng.usize_range(0, cap + 16);
                    let src: Vec<u64> = (0..k).map(|i| next_val + i as u64).collect();
                    let pushed = prod.push_slice(&src);
                    let expected = k.min(cap - model.len());
                    assert_eq!(pushed, expected, "step {step}");
                    for &v in &src[..pushed] {
                        model.push_back(v);
                    }
                    next_val += pushed as u64;
                }
                1 => {
                    let k = rng.usize_range(0, cap + 16);
                    let mut dst = vec![u64::MAX; k];
                    let popped = cons.pop_slice(&mut dst);
                    let expected = k.min(model.len());
                    assert_eq!(popped, expected, "step {step}");
                    for &got in &dst[..popped] {
                        assert_eq!(Some(got), model.pop_front());
                    }
                }
                2 => {
                    let k = rng.usize_range(0, 32);
                    let mut batch = cons.batch();
                    for _ in 0..k {
                        assert_eq!(batch.pop(), model.pop_front());
                    }
                }
                _ => {
                    let k = rng.usize_range(0, 16);
                    let skipped = cons.skip(k);
                    assert_eq!(skipped, k.min(model.len()));
                    for _ in 0..skipped {
                        model.pop_front();
                    }
                }
            }
        }
    }
}

#[test]
fn render_encode_decode_and_db_to_linear_are_total_finite_and_bounded() {
    let specials = [
        0.0f32,
        -0.0,
        1e-40,
        -1e-40,
        f32::MIN_POSITIVE,
        -f32::MIN_POSITIVE,
        0.5,
        -0.5,
        0.85,
        -0.85,
        1.0,
        -1.0,
        100.0,
        -100.0,
        f32::MAX,
        f32::MIN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for &x in &specials {
        let g = db_to_linear(x);
        assert!(g.is_finite() && g >= 0.0, "db_to_linear({x}) invalid: {g}");
    }

    // Monotonicity on finite inputs.
    let mut prev_db = db_to_linear(-100.0);
    for i in -1000..=1000 {
        let x = i as f32 * 0.1;
        let g = db_to_linear(x);
        assert!(g >= prev_db - 1e-6, "db_to_linear not monotone at {x}: {g} < {prev_db}");
        prev_db = g;
    }

    // Sample format encode/decode never panics and stays finite & bounded on all formats.
    let mut rng = Rng(0xDEAD_BEEF_CAFE_1234);
    for sample_format in [
        SampleFormat::F32,
        SampleFormat::I16,
        SampleFormat::I24Packed,
        SampleFormat::I24In32,
        SampleFormat::I32,
    ] {
        let fmt = StreamFormat {
            sample_rate: 48_000,
            channels: 2,
            sample_format,
        };
        let stride = 2 * sample_format.bytes_per_sample();
        let mut raw = vec![0u8; stride * specials.len()];
        let frames: Vec<[f32; 2]> = specials.iter().map(|&x| [x, -x]).collect();
        let peak = encode_render_buffer(&frames, fmt, ChannelMix::Stereo, 1.0, &mut raw);
        assert!(peak.is_finite() && peak <= 1.0, "peak invalid for {sample_format:?}: {peak}");
        let mut decoded = Vec::new();
        decode_capture_buffer(&raw, specials.len(), fmt, &mut decoded);
        assert_eq!(decoded.len(), specials.len());
        for (i, &[l, r]) in decoded.iter().enumerate() {
            assert!(l.is_finite() && r.is_finite(), "{sample_format:?} non-finite on {}", specials[i]);
            assert!((-1.01..=1.01).contains(&l) && (-1.01..=1.01).contains(&r));
        }

        // Round-trip inside linear knee (-0.85..=0.85).
        let rand_frames: Vec<[f32; 2]> = (0..512)
            .map(|_| [rng.f32_signed(0.85), rng.f32_signed(0.85)])
            .collect();
        let mut raw2 = vec![0u8; stride * rand_frames.len()];
        encode_render_buffer(&rand_frames, fmt, ChannelMix::Stereo, 1.0, &mut raw2);
        let mut back = Vec::new();
        decode_capture_buffer(&raw2, rand_frames.len(), fmt, &mut back);
        for (orig, got) in rand_frames.iter().zip(back.iter()) {
            assert!((orig[0] - got[0]).abs() < 1e-3 && (orig[1] - got[1]).abs() < 1e-3);
        }
    }
}
