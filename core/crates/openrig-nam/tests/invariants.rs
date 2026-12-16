//! Property tests and invariant proofs for `openrig-nam`.

use openrig_nam::resample::{Resampler, RoundTripPlan};
use openrig_nam::NamModel;

#[test]
fn nam_loader_rejects_non_finite_f32_overflow_weights() {
    // 1e40 is valid JSON f64, but overflows to f32::INFINITY.
    let bad = r#"{
        "version": "0.5.4",
        "architecture": "Linear",
        "config": { "receptive_field": 2, "bias": false },
        "weights": [1.0, 1e40]
    }"#;
    let err = NamModel::from_bytes(bad.as_bytes()).err().expect("must reject non-finite weight");
    assert!(err.to_string().contains("finite"), "unexpected error: {err}");
}

#[test]
fn nam_loader_rejects_short_and_trailing_weights() {
    let short = r#"{
        "version": "0.5.4",
        "architecture": "Linear",
        "config": { "receptive_field": 3, "bias": false },
        "weights": [1.0, 2.0]
    }"#;
    assert!(NamModel::from_bytes(short.as_bytes()).is_err());

    let extra = r#"{
        "version": "0.5.4",
        "architecture": "Linear",
        "config": { "receptive_field": 2, "bias": false },
        "weights": [1.0, 2.0, 3.0]
    }"#;
    assert!(NamModel::from_bytes(extra.as_bytes()).is_err());
}

#[test]
fn gated_and_grouped_wavenet_and_lstm_are_block_size_invariant_and_finite() {
    // Build a synthetic grouped + gated WaveNet and a 2-layer LSTM and verify block-size invariance
    // (1-sample vs 4-sample tiled vs 48-sample) and exact finiteness.
    let lstm_json = serde_json::json!({
        "version": "0.5.4",
        "architecture": "LSTM",
        "config": { "num_layers": 2, "input_size": 1, "hidden_size": 8 },
        "weights": (0..(4 * 8 * 9 + 32 + 8 + 8 + 4 * 8 * 16 + 32 + 8 + 8 + 8 + 1))
            .map(|i| (i as f64 * 0.37).sin() * 0.15)
            .collect::<Vec<_>>()
    })
    .to_string();

    let wn_weights: Vec<f64> = (0..609).map(|i| (i as f64 * 0.29).cos() * 0.12).collect();
    let wn_json = serde_json::json!({
        "version": "0.7.0",
        "architecture": "WaveNet",
        "config": {
            "layers": [{
                "input_size": 1,
                "condition_size": 1,
                "head_size": 1,
                "channels": 8,
                "kernel_size": 3,
                "dilations": [1, 2],
                "activation": "Tanh",
                "gating_mode": "gated",
                "secondary_activation": "Sigmoid",
                "groups_input": 2,
                "head_bias": false
            }],
            "head_scale": 0.5
        },
        "weights": wn_weights
    })
    .to_string();

    let input: Vec<f32> = (0..128).map(|i| (i as f32 * 0.13).sin() * 0.6).collect();
    for (label, json) in [("LSTM", &lstm_json), ("WaveNet-gated-grouped", &wn_json)] {
        let mut m1 = NamModel::from_bytes(json.as_bytes()).unwrap_or_else(|e| panic!("{label}: {e}"));
        let mut m2 = NamModel::from_bytes(json.as_bytes()).unwrap();
        let mut y_whole = vec![0.0f32; input.len()];
        m1.process(&input, &mut y_whole);

        let mut y_chunked = vec![0.0f32; input.len()];
        let mut off = 0;
        for &sz in &[1usize, 3, 4, 7, 13, 48, 52] {
            let take = sz.min(input.len() - off);
            if take == 0 {
                break;
            }
            m2.process(&input[off..off + take], &mut y_chunked[off..off + take]);
            off += take;
        }
        assert_eq!(off, input.len());
        for i in 0..input.len() {
            assert!(y_whole[i].is_finite(), "{label} non-finite at {i}");
            assert!(
                (y_whole[i] - y_chunked[i]).abs() < 1e-5,
                "{label} block-size drift at {i}: {} vs {}",
                y_whole[i],
                y_chunked[i]
            );
        }
    }
}

#[test]
fn resampler_chunk_invariance_and_exact_ratio() {
    let plan = RoundTripPlan::new(44_100, 48_000, 48, 441);
    let mut r_ref = Resampler::<1>::new(44_100, 48_000, 1024);
    let mut r_split = Resampler::<1>::new(44_100, 48_000, 1024);

    // Warm up 1 period (441 -> steady phase), then each 441-sample period yields exactly 480 samples.
    let warmup: Vec<[f32; 1]> = vec![[0.0]; 441];
    r_ref.push(&warmup);
    let mut tmp = vec![[0.0f32; 1]; 4096];
    let _ = r_ref.pull(&mut tmp);
    r_split.push(&warmup);
    let _ = r_split.pull(&mut tmp);

    let input: Vec<[f32; 1]> = (0..441 * 4).map(|i| [(i as f32 * 0.04).sin() * 0.5]).collect();
    let mut ref_out = Vec::new();
    for chunk in input.chunks(441) {
        r_ref.push(chunk);
        let n = r_ref.pull(&mut tmp);
        ref_out.extend_from_slice(&tmp[..n]);
    }
    assert_eq!(ref_out.len(), 480 * 4);

    let mut split_out = Vec::new();
    let mut off = 0;
    let sizes = [1usize, 7, 13, 64, 19, 100, 3];
    let mut si = 0;
    while off < input.len() {
        let take = sizes[si % sizes.len()].min(input.len() - off);
        si += 1;
        r_split.push(&input[off..off + take]);
        let n = r_split.pull(&mut tmp);
        split_out.extend_from_slice(&tmp[..n]);
        off += take;
    }
    assert_eq!(split_out, ref_out, "resampler output must be bit-exact across chunk splits");
    assert!(plan.up_buffer_for(441) >= 480);
}
