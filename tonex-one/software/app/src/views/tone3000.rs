//! The TONE3000 window: core's shared browser window (`openrig_tone3000::window`), its actions
//! turned into this app's intents.

use crate::intent::Intent;
use crate::tonex::TonexIntent;
use eframe::egui;
use crate::tonex::TonexManager;
use openrig_tone3000::{Action, Browser, BrowserUi};
use std::path::Path;

pub fn show(ctx: &egui::Context, b: &Browser, st: &mut BrowserUi, tonex: &TonexManager, out: &mut Vec<Intent>) {
    let slot_names: Vec<String> = tonex.presets().iter().map(|p| p.name.clone()).collect();
    let (slot, unit) = (st.into.slot, st.into.unit);
    let loaded = [tonex.file_in(slot, unit, false).map(Path::new), tonex.file_in(slot, unit, true).map(Path::new)];
    let target = crate::tone3000::target(&slot_names, loaded, tonex.sending_to_pedal());
    let mut actions = Vec::new();
    openrig_tone3000::window::show(ctx, b, st, &target, &mut actions);
    for a in actions {
        out.push(match a {
            Action::Request(r) => Intent::Tone3000(r),
            Action::Load(l) => Intent::Tone3000Load(l),
            Action::SelectSlot(s) => Intent::Tonex(TonexIntent::SelectSlot(s.min(15) as u8)),
        });
    }
}
