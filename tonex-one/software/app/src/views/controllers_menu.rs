//! This app's section of the Controllers panel's MIDI list (core's `controllers`): which
//! controller's map the panel shows when several are connected, and the MIDI devices on this
//! computer (each can be ignored). Bluetooth has its own section in the panel.
//!
//! It only reads the surface (`ControllersMenu`) and returns intents. Rows wrap and stay within a
//! phone's width.

use crate::intent::Intent;
use crate::midi_surface::ControllersMenu;
use crate::theme;
use eframe::egui::{self, RichText};

/// Draws the section. Returns `true` to close the panel (nothing here does now).
pub fn section(ui: &mut egui::Ui, menu: &ControllersMenu, out: &mut Vec<Intent>) -> bool {
    let max_w = ui.available_width().min(openrig_core::bluetooth_panel::PANEL_WIDTH);
    if !menu.entries.is_empty() {
        ui.label(RichText::new("Map shown (each controller has its own):").size(11.5).color(theme::MUTED));
        for e in &menu.entries {
            let text = RichText::new(format!("{}  ·  {}", e.name, e.detail)).size(12.0);
            let row = egui::Button::new(text).selected(e.selected).min_size(egui::vec2(max_w, 0.0));
            if ui.add(row).clicked() && !e.selected {
                out.push(Intent::MidiShowController(e.shown.clone()));
            }
        }
        ui.add_space(4.0);
    }

    if !menu.ports.is_empty() || !menu.ignored_unplugged.is_empty() {
        let n_ignored = menu.ports.iter().filter(|p| p.ignored).count() + menu.ignored_unplugged.len();
        ui.horizontal(|ui| {
            ui.set_max_width(max_w);
            ui.label(RichText::new("MIDI devices on this computer:").size(11.5).strong().color(theme::MUTED));
            if n_ignored > 0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Allow all")
                        .on_hover_text("Re-enable every ignored MIDI device")
                        .clicked()
                    {
                        out.push(Intent::MidiClearIgnoredPorts);
                    }
                });
            }
        });
        for p in &menu.ports {
            let mut enabled = !p.ignored;
            let (status_txt, status_col) = if p.ignored {
                ("Ignored", theme::MUTED)
            } else if p.active {
                ("Active", theme::OK)
            } else {
                ("", theme::MUTED)
            };
            let label = if p.ignored {
                RichText::new(&p.name).size(12.0).color(theme::MUTED)
            } else {
                RichText::new(&p.name).size(12.0)
            };
            let tip = if p.ignored {
                format!("Ignored: OpenRig leaves {} closed. Check to enable it.", p.name)
            } else {
                format!("Uncheck to ignore {} (remembered across restarts and frees the port for DAWs/other apps)", p.name)
            };
            ui.horizontal(|ui| {
                ui.set_max_width(max_w);
                if ui.checkbox(&mut enabled, label).on_hover_text(tip).changed() {
                    out.push(Intent::MidiSetPortIgnored {
                        port: p.name.clone(),
                        ignored: !enabled,
                    });
                }
                if !status_txt.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(status_txt).size(10.5).color(status_col));
                    });
                }
            });
        }
        for name in &menu.ignored_unplugged {
            ui.horizontal(|ui| {
                ui.set_max_width(max_w);
                ui.label(RichText::new(format!("{name} (unplugged · ignored)")).size(11.5).color(theme::MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("x").on_hover_text("Remove from ignored MIDI devices").clicked() {
                        out.push(Intent::MidiSetPortIgnored {
                            port: name.clone(),
                            ignored: false,
                        });
                    }
                });
            });
        }
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Uncheck a device to ignore it across restarts (frees the port for DAWs). Applies to controllers on this computer/device only; controllers plugged into the pedal's USB port are handled by the pedal.",
                )
                .size(10.5)
                .color(theme::MUTED),
            )
            .wrap(),
        );
        ui.add_space(4.0);
    }

    false
}
