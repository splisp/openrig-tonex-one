//! Dynamic EQ frequency response graph (ToneX #33): what a dynamic EQ does to the spectrum, drawn
//! the way the Parametric EQ panel draws its curve, plus the parts only a dynamic EQ has:
//!
//! - the **static curve**: the bands at their static gain (what plays while the signal stays below
//!   every threshold);
//! - the **live curve**: the bands at the gain the device reports right now;
//! - **range shading** per band: everywhere that band's gain can move, from its static gain to
//!   static + range x amount;
//! - **band points** to drag: left / right = frequency, up / down = static gain, wheel = Q,
//!   double-click = static gain back to 0 dB.
//!
//! The model is the common parallel dynamic EQ: every band is a constant-peak band-pass `BP` at its
//! frequency and Q, and the output is `x + sum((g - 1) * BP(x))`, so the response at a frequency is
//! `|1 + sum((g - 1) * BP(e^jw))|`. Device-neutral: the caller passes plain Hz / dB / Q per band and
//! gets the edits back in the same units.

use crate::theme;
use crate::widgets::wheel_steps;
use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke};

/// Sample rate the response is computed at (the devices run their DSP at 48 kHz).
pub const GRAPH_FS: f32 = 48_000.0;
/// The graph's dB range: +-this.
pub const GRAPH_DB: f32 = 18.0;

/// One band, as the graph shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DynEqBandView {
    /// The band runs.
    pub on: bool,
    pub freq_hz: f32,
    pub q: f32,
    /// Gain while the band's level stays below its threshold.
    pub static_db: f32,
    /// How far the gain moves (at full amount) above the threshold; negative cuts.
    pub range_db: f32,
    /// The gain the device reports now, if it reports one.
    pub live_db: Option<f32>,
    pub color: Color32,
}

/// What the user did on the graph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DynEqGraphEdit {
    /// Dragged band `band` to `freq_hz` / `static_db`.
    Move { band: usize, freq_hz: f32, static_db: f32 },
    /// Wheel on band `band`: Q up (`> 0`) or down by that many steps.
    Q { band: usize, steps: i32 },
    /// Double-click on band `band`: static gain back to 0 dB.
    ResetGain { band: usize },
}

/// The gain limits a band's movement is clamped to (what the device can play).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GainLimits {
    pub min_db: f32,
    pub max_db: f32,
}

impl Default for GainLimits {
    fn default() -> Self {
        Self { min_db: -36.0, max_db: 18.0 }
    }
}

/// Complex response of a constant-peak (0 dB) RBJ band-pass at `w` (rad/sample).
fn bandpass_at(freq_hz: f32, q: f32, w: f64) -> (f64, f64) {
    let f0 = freq_hz.clamp(10.0, 21_000.0) as f64;
    let q = q.clamp(0.1, 40.0) as f64;
    let w0 = std::f64::consts::TAU * f0 / GRAPH_FS as f64;
    let alpha = w0.sin() / (2.0 * q);
    let a0 = 1.0 + alpha;
    let (b0, a1, a2) = (alpha / a0, -2.0 * w0.cos() / a0, (1.0 - alpha) / a0);
    // H(z) = b0 (1 - z^-2) / (1 + a1 z^-1 + a2 z^-2), z = e^jw
    let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
    let (nr, ni) = (b0 * (1.0 - c2), b0 * s2);
    let (dr, di) = (1.0 + a1 * c1 + a2 * c2, -(a1 * s1 + a2 * s2));
    let den = dr * dr + di * di;
    if den <= 1e-30 {
        return (0.0, 0.0);
    }
    ((nr * dr + ni * di) / den, (ni * dr - nr * di) / den)
}

fn db_to_lin(db: f32) -> f64 {
    10f64.powf(db as f64 / 20.0)
}

/// Response (dB) at `hz` with band `k` at linear gain `gains[k]` (bands that are off add nothing).
pub fn response_db(bands: &[DynEqBandView], gains_db: &[f32], hz: f32) -> f32 {
    let w = std::f64::consts::TAU * hz as f64 / GRAPH_FS as f64;
    let (mut re, mut im) = (1.0f64, 0.0f64);
    for (b, &g) in bands.iter().zip(gains_db) {
        if !b.on {
            continue;
        }
        let (hr, hi) = bandpass_at(b.freq_hz, b.q, w);
        let d = db_to_lin(g) - 1.0;
        re += d * hr;
        im += d * hi;
    }
    (10.0 * (re * re + im * im).max(1e-12).log10()) as f32
}

fn hz_to_x(rect: Rect, hz: f32) -> f32 {
    let norm = ((hz.clamp(20.0, 20_000.0) / 20.0).log10() / 3.0).clamp(0.0, 1.0);
    rect.left() + norm * rect.width()
}

fn x_to_hz(rect: Rect, x: f32) -> f32 {
    let norm = ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
    20.0 * 1000.0_f32.powf(norm)
}

fn db_to_y(rect: Rect, db: f32) -> f32 {
    let norm = (1.0 - (db.clamp(-GRAPH_DB, GRAPH_DB) + GRAPH_DB) / (2.0 * GRAPH_DB)).clamp(0.0, 1.0);
    rect.top() + norm * rect.height()
}

fn y_to_db(rect: Rect, y: f32) -> f32 {
    let norm = ((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
    GRAPH_DB - norm * 2.0 * GRAPH_DB
}

/// A filled band between two curves of the same x positions.
fn fill_between(p: &egui::Painter, top: &[Pos2], bottom: &[Pos2], color: Color32) {
    if top.len() < 2 || top.len() != bottom.len() {
        return;
    }
    let mut mesh = egui::Mesh::default();
    let uv = egui::epaint::WHITE_UV;
    for (a, b) in top.iter().zip(bottom) {
        mesh.vertices.push(egui::epaint::Vertex { pos: *a, uv, color });
        mesh.vertices.push(egui::epaint::Vertex { pos: *b, uv, color });
    }
    for i in 0..(top.len() - 1) as u32 {
        let v = i * 2;
        mesh.indices.extend_from_slice(&[v, v + 2, v + 3, v, v + 3, v + 1]);
    }
    p.add(egui::Shape::mesh(mesh));
}

fn grid(p: &egui::Painter, rect: Rect) {
    p.rect_filled(rect, CornerRadius::same(8), Color32::from_rgb(16, 18, 24));
    let label = Color32::from_rgb(95, 102, 118);
    for &(hz, lbl) in &[
        (50.0, "50"),
        (100.0, "100"),
        (250.0, "250"),
        (500.0, "500"),
        (1000.0, "1k"),
        (2000.0, "2k"),
        (4000.0, "4k"),
        (8000.0, "8k"),
        (16000.0, "16k"),
    ] {
        let x = hz_to_x(rect, hz);
        p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0_f32, Color32::from_rgb(30, 34, 42)));
        p.text(pos2(x + 3.0, rect.bottom() - 4.0), egui::Align2::LEFT_BOTTOM, lbl, FontId::monospace(9.0), label);
    }
    for &(db, lbl) in &[(12.0, "+12"), (6.0, ""), (0.0, "0 dB"), (-6.0, ""), (-12.0, "-12")] {
        let y = db_to_y(rect, db);
        let col = if db == 0.0 { Color32::from_rgb(60, 66, 80) } else { Color32::from_rgb(28, 31, 40) };
        p.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0_f32, col));
        if !lbl.is_empty() {
            p.text(pos2(rect.left() + 5.0, y - 2.0), egui::Align2::LEFT_BOTTOM, lbl, FontId::monospace(9.0), label);
        }
    }
}

/// The graph, `height` px tall, the full width. `amount` (0..1) scales every band's range, as the
/// device does; `accent` draws the live curve. `selected` is the band whose controls the caller
/// shows; a click or drag selects.
#[allow(clippy::too_many_arguments)]
pub fn show_dyneq_graph(
    ui: &mut egui::Ui,
    id: egui::Id,
    accent: Color32,
    bands: &[DynEqBandView],
    amount: f32,
    limits: GainLimits,
    selected: &mut usize,
    height: f32,
) -> Option<DynEqGraphEdit> {
    let width = ui.available_width().max(240.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    grid(&p, rect);

    let steps = ((rect.width() / 2.0) as usize).clamp(96, 720);
    let xs: Vec<f32> = (0..=steps).map(|s| rect.left() + rect.width() * s as f32 / steps as f32).collect();
    let curve = |gains: &[f32]| -> Vec<Pos2> {
        xs.iter().map(|&x| pos2(x, db_to_y(rect, response_db(bands, gains, x_to_hz(rect, x))))).collect()
    };
    let amount = amount.clamp(0.0, 1.0);
    let clamp = |db: f32| db.clamp(limits.min_db, limits.max_db);

    // Range shading: each band alone, from its static gain to where its range can take it.
    for (k, b) in bands.iter().enumerate() {
        if !b.on || (b.range_db * amount).abs() < 0.05 {
            continue;
        }
        let mut lo = vec![0.0f32; bands.len()];
        let mut hi = lo.clone();
        lo[k] = clamp(b.static_db);
        hi[k] = clamp(b.static_db + b.range_db * amount);
        let col = Color32::from_rgba_unmultiplied(b.color.r(), b.color.g(), b.color.b(), if k == *selected { 54 } else { 30 });
        fill_between(&p, &curve(&lo), &curve(&hi), col);
    }

    // Static curve (what plays below the thresholds), then the live one on top.
    let statics: Vec<f32> = bands.iter().map(|b| clamp(b.static_db)).collect();
    let static_pts = curve(&statics);
    let zero: Vec<Pos2> = xs.iter().map(|&x| pos2(x, db_to_y(rect, 0.0))).collect();
    fill_between(&p, &static_pts, &zero, Color32::from_rgba_unmultiplied(200, 205, 215, 14));
    p.add(egui::Shape::line(static_pts, Stroke::new(1.5_f32, Color32::from_rgb(150, 156, 170))));
    if bands.iter().any(|b| b.on && b.live_db.is_some()) {
        let live: Vec<f32> = bands.iter().map(|b| clamp(b.live_db.unwrap_or(b.static_db))).collect();
        p.add(egui::Shape::line(curve(&live), Stroke::new(2.2_f32, accent)));
    }

    // Band points.
    let mut edit = None;
    for (k, b) in bands.iter().enumerate() {
        let center = pos2(hz_to_x(rect, b.freq_hz), db_to_y(rect, b.static_db));
        let hit = Rect::from_center_size(center, vec2(24.0, 24.0));
        let resp = ui.interact(hit, id.with(("dyneq_node", k)), Sense::click_and_drag());
        if resp.clicked() || resp.dragged() {
            *selected = k;
        }
        if resp.double_clicked() {
            edit = Some(DynEqGraphEdit::ResetGain { band: k });
        } else if resp.dragged() {
            if let Some(ptr) = resp.interact_pointer_pos() {
                edit = Some(DynEqGraphEdit::Move {
                    band: k,
                    freq_hz: x_to_hz(rect, ptr.x),
                    static_db: y_to_db(rect, ptr.y).clamp(-12.0, 12.0),
                });
            }
        }
        let w = wheel_steps(ui, &resp);
        if w != 0 {
            *selected = k;
            edit = Some(DynEqGraphEdit::Q { band: k, steps: w });
        }

        // Where the band is now, joined to its point.
        if let (true, Some(live)) = (b.on, b.live_db) {
            let ly = db_to_y(rect, clamp(live));
            if (ly - center.y).abs() > 1.5 {
                p.line_segment([center, pos2(center.x, ly)], Stroke::new(1.5_f32, b.color.gamma_multiply(0.7)));
                p.circle_filled(pos2(center.x, ly), 3.0, b.color);
            }
        }
        let is_sel = *selected == k;
        let r = if is_sel { 9.5 } else if resp.hovered() { 8.5 } else { 7.5 };
        if is_sel {
            p.circle_stroke(center, r + 3.0, Stroke::new(1.5_f32, b.color.gamma_multiply(0.55)));
        }
        let fill = if b.on { b.color } else { Color32::from_rgb(44, 48, 60) };
        p.circle_filled(center, r, fill);
        p.circle_stroke(center, r, Stroke::new(1.2_f32, Color32::from_rgb(18, 20, 26)));
        let txt = if b.on { Color32::from_rgb(14, 16, 20) } else { theme::MUTED };
        p.text(center, egui::Align2::CENTER_CENTER, format!("{}", k + 1), FontId::proportional(if is_sel { 10.5 } else { 9.5 }), txt);
        resp.on_hover_text(format!(
            "Band {}{} · {:.0} Hz · Q {:.2}\nGain {:+.1} dB · Range {:+.1} dB\nDrag: Frequency / Gain · Wheel: Q · Double-click: Gain 0 dB",
            k + 1,
            if b.on { "" } else { " (off)" },
            b.freq_hz,
            b.q,
            b.static_db,
            b.range_db,
        ));
    }

    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0_f32, Color32::from_rgb(48, 52, 64)), egui::StrokeKind::Inside);
    edit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(freq_hz: f32, q: f32, static_db: f32) -> DynEqBandView {
        DynEqBandView { on: true, freq_hz, q, static_db, range_db: -6.0, live_db: None, color: Color32::WHITE }
    }

    #[test]
    fn a_band_at_its_gain_peaks_there_and_leaves_the_rest_alone() {
        let b = [band(1000.0, 1.0, -6.0)];
        assert!((response_db(&b, &[-6.0], 1000.0) + 6.0).abs() < 0.05, "{}", response_db(&b, &[-6.0], 1000.0));
        assert!(response_db(&b, &[-6.0], 30.0).abs() < 0.3);
        assert!(response_db(&b, &[-6.0], 18_000.0).abs() < 0.3);
        assert!(response_db(&b, &[0.0], 1000.0).abs() < 1e-4, "0 dB: flat");
        let boost = response_db(&b, &[6.0], 1000.0);
        assert!((boost - 6.0).abs() < 0.05, "{boost}");
    }

    #[test]
    fn bands_that_are_off_add_nothing_and_two_bands_sum() {
        let mut b = [band(100.0, 1.0, -6.0), band(5000.0, 1.0, -6.0)];
        b[1].on = false;
        assert!(response_db(&b, &[-6.0, -6.0], 5000.0).abs() < 0.3);
        b[1].on = true;
        assert!(response_db(&b, &[-6.0, -6.0], 5000.0) < -5.5);
        assert!(response_db(&b, &[-6.0, -6.0], 100.0) < -5.5);
    }

    #[test]
    fn the_scale_round_trips() {
        let r = Rect::from_min_size(pos2(10.0, 20.0), vec2(400.0, 160.0));
        for hz in [20.0, 108.0, 1000.0, 19_000.0] {
            assert!((x_to_hz(r, hz_to_x(r, hz)) - hz).abs() / hz < 1e-3);
        }
        for db in [-18.0, -6.0, 0.0, 12.0] {
            assert!((y_to_db(r, db_to_y(r, db)) - db).abs() < 1e-3);
        }
    }
}
