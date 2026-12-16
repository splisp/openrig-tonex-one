//! Stacked LSTM with a linear head (NAM "LSTM" architecture).
//!
//! Weight order per layer: the gate matrix `(4H, I + H)` row-major (gate order i, f, g, o, as
//! in PyTorch, acting on `[x; h]`), the combined gate bias `(4H)`, the initial hidden state
//! `(H)` and the initial cell state `(H)`. Then the head matrix `(out, H)` row-major and its
//! bias `(out)`.

use serde_json::Value;

use crate::arch::Dsp;
use crate::error::Result;
use crate::json::{positive_field, positive_or, usize_field};
use crate::nn::activation::{sigmoid, tanh};
use crate::nn::kernel::{by_width, mac, mac_dyn};
use crate::weights::WeightReader;

struct Cell {
    input: usize,
    hidden: usize,
    /// Transposed input-major gate matrix `(I + H, 4H)` so `gates = b + W * xh` streams `xh[j]`
    /// across contiguous output accumulators without horizontal FP reduction dependencies.
    wt: Vec<f32>,
    b: Vec<f32>,
    h0: Vec<f32>,
    c0: Vec<f32>,
    /// `[x; h]`.
    xh: Vec<f32>,
    c: Vec<f32>,
    gates: Vec<f32>,
}

impl Cell {
    fn load(input: usize, hidden: usize, r: &mut WeightReader) -> Result<Cell> {
        let cols = input + hidden;
        let rows = 4 * hidden;
        let w_src = r.take(rows * cols)?;
        let mut wt = vec![0.0; cols * rows];
        for row in 0..rows {
            let src_row = &w_src[row * cols..(row + 1) * cols];
            for col in 0..cols {
                wt[col * rows + row] = src_row[col];
            }
        }
        let b = r.take(rows)?.to_vec();
        let h0 = r.take(hidden)?.to_vec();
        let c0 = r.take(hidden)?.to_vec();
        let mut cell = Cell {
            input,
            hidden,
            wt,
            b,
            h0,
            c0,
            xh: vec![0.0; cols],
            c: vec![0.0; hidden],
            gates: vec![0.0; rows],
        };
        cell.clear();
        Ok(cell)
    }

    fn clear(&mut self) {
        self.xh[..self.input].fill(0.0);
        self.xh[self.input..].copy_from_slice(&self.h0);
        self.c.copy_from_slice(&self.c0);
    }

    fn hidden_state(&self) -> &[f32] {
        &self.xh[self.input..]
    }

    fn step(&mut self, x: &[f32]) {
        let (i_n, h) = (self.input, self.hidden);
        self.xh[..i_n].copy_from_slice(x);
        let rows = 4 * h;
        by_width!(
            rows,
            O => {
                let mut acc: [f32; O] = self.b[..O].try_into().expect("bias has O entries");
                mac::<O>(&mut acc, &self.wt, &self.xh);
                self.gates[..O].copy_from_slice(&acc);
            },
            {
                self.gates.copy_from_slice(&self.b);
                mac_dyn(&mut self.gates, &self.wt, &self.xh);
            }
        );
        let (gi, rest) = self.gates.split_at(h);
        let (gf, rest) = rest.split_at(h);
        let (gg, go) = rest.split_at(h);
        let h_out = &mut self.xh[i_n..i_n + h];
        for k in 0..h {
            let c_new = sigmoid(gf[k]) * self.c[k] + sigmoid(gi[k]) * tanh(gg[k]);
            self.c[k] = c_new;
            h_out[k] = sigmoid(go[k]) * tanh(c_new);
        }
    }
}

pub(crate) struct Lstm {
    in_channels: usize,
    out_channels: usize,
    layers: Vec<Cell>,
    head_w: Vec<f32>,
    head_b: Vec<f32>,
    prewarm: usize,
}

impl Lstm {
    pub fn build(cfg: &Value, weights: &[f32], sample_rate: Option<f64>) -> Result<Lstm> {
        let ctx = "LSTM";
        let num_layers = usize_field(cfg, "num_layers", ctx)?;
        let input_size = positive_field(cfg, "input_size", ctx)?;
        let hidden = positive_field(cfg, "hidden_size", ctx)?;
        let in_channels = positive_or(cfg, "in_channels", 1, ctx)?;
        let out_channels = positive_or(cfg, "out_channels", 1, ctx)?;
        if in_channels != input_size {
            return Err(crate::error::invalid("LSTM: in_channels must equal input_size"));
        }
        if num_layers == 0 {
            return Err(crate::error::invalid("LSTM: num_layers must be >= 1"));
        }
        let mut r = WeightReader::new(weights);
        let layers = (0..num_layers)
            .map(|i| Cell::load(if i == 0 { input_size } else { hidden }, hidden, &mut r))
            .collect::<Result<Vec<_>>>()?;
        let head_w = r.take(out_channels * hidden)?.to_vec();
        let head_b = r.take(out_channels)?.to_vec();
        r.finish()?;
        // NeuralAmpModelerCore runs half a second of silence (at least one sample).
        let prewarm = sample_rate.map_or(1, |sr| ((0.5 * sr) as usize).max(1));
        Ok(Lstm { in_channels, out_channels, layers, head_w, head_b, prewarm })
    }
}

impl Dsp for Lstm {
    fn num_inputs(&self) -> usize {
        self.in_channels
    }

    fn num_outputs(&self) -> usize {
        self.out_channels
    }

    fn set_max_block(&mut self, _max_block: usize) {
        self.clear();
    }

    fn process(&mut self, input: &[f32], output: &mut [f32], n: usize) {
        let (i_n, o_n) = (self.in_channels, self.out_channels);
        for (x, y) in input[..n * i_n].chunks_exact(i_n).zip(output[..n * o_n].chunks_exact_mut(o_n)) {
            self.layers[0].step(x);
            for l in 1..self.layers.len() {
                let (done, rest) = self.layers.split_at_mut(l);
                rest[0].step(done[l - 1].hidden_state());
            }
            let h = self.layers.last().expect("num_layers >= 1").hidden_state();
            for ((y, row), b) in y.iter_mut().zip(self.head_w.chunks_exact(h.len())).zip(&self.head_b) {
                *y = b + row.iter().zip(h).map(|(w, h)| w * h).sum::<f32>();
            }
        }
    }

    fn clear(&mut self) {
        for l in &mut self.layers {
            l.clear();
        }
    }

    fn prewarm_samples(&self) -> usize {
        self.prewarm
    }
}
