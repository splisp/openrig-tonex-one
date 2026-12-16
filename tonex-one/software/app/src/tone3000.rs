//! TONE3000 in the ToneX One editor: core's shared browser (`openrig_tone3000`), with what a
//! load means on this pedal. A capture goes into NAM 1 / NAM 2 of the chosen preset with a
//! credit in its notes (tone, creator, licence, link; one undo step with the load); an IR goes
//! into Cab 1 / Cab 2. Files land in `<data>/tone3000/<tone>/` next to their credit note.

use crate::tonex::TonexIntent;
use openrig_tone3000::{FileKind, Loaded, TargetSpec};
use std::path::Path;

/// What each unit is called: a capture's block, then an IR's cab.
pub const UNITS: &[[&str; 2]] = &[["NAM 1", "Cab 1"], ["NAM 2", "Cab 2"]];

/// Where the TONE3000 window loads on ToneX One: the 16 preset slots, by name; `loaded` is what
/// the bar's slot and unit hold now (capture, IR), `sending` a load still going to the pedal.
pub fn target<'a>(slot_names: &'a [String], loaded: [Option<&'a Path>; 2], sending: bool) -> TargetSpec<'a> {
    TargetSpec { device: "ToneX One", slots: slot_names, units: UNITS, note: Some("A2-Lite captures run natively on ToneX One"), loaded, sending }
}

/// Whether ToneX One plays a downloaded file (the browser greys out the others): a capture
/// must hold a NAM A2-Lite model. Runs on the browser's listing thread.
pub fn playable(path: &Path, kind: FileKind) -> Option<String> {
    match kind {
        FileKind::Nam => pod_midi::tonex::extract_a2lite_with_meta(path).err().map(|_| "Not an A2 capture: ToneX One plays NAM A2 (A2-Lite) captures".to_string()),
        FileKind::Ir => None,
    }
}

/// The browser's files folder, `pod_store`'s data folder (where they always were).
pub fn dirs() -> openrig_tone3000::Dirs {
    openrig_tone3000::Dirs { data: pod_store::data_dir() }
}

/// What loading a TONE3000 file does on ToneX One: a NAM capture goes into NAM block `unit`
/// (0 = NAM 1, 1 = NAM 2) and credits the tone in the preset's notes; an IR goes into cab `unit`
/// (#30: an IR used to open a file dialog, or be sent to a NAM block as a capture).
pub fn load_intent(l: &Loaded) -> TonexIntent {
    let slot = l.into.slot.min(15) as u8;
    let unit = l.into.unit & 1;
    let path = l.path.to_string_lossy().into_owned();
    match l.kind {
        FileKind::Nam => TonexIntent::LoadCaptureWithCredit { slot, nam_unit: unit, path, credit: openrig_tone3000::credit_note(&l.credit) },
        FileKind::Ir => TonexIntent::LoadIrFile { slot, cab_unit: unit, path },
    }
}

/// Finished downloads waiting to load, in order. Loading an IR can ask a question (long IR,
/// Cab 2 memory); the next load waits until it's answered, so a download finishing in the
/// background never replaces a question that's on screen.
#[derive(Default)]
pub struct PendingLoads(std::collections::VecDeque<TonexIntent>);

impl PendingLoads {
    pub fn push(&mut self, load: TonexIntent) {
        self.0.push_back(load);
    }

    /// The next load to apply, unless a cab-IR question is open.
    pub fn next(&mut self, question_open: bool) -> Option<TonexIntent> {
        if question_open {
            None
        } else {
            self.0.pop_front()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openrig_tone3000::{Placement, Provenance};
    use std::path::PathBuf;

    fn loaded(file: &str, kind: FileKind, slot: usize, unit: u8) -> Loaded {
        let credit = Provenance { tone_id: 7, model_id: 70, title: "Plexi".into(), creator: "tester".into(), license: Some("cc-by".into()), url: "https://www.tone3000.com/tones/7".into() };
        Loaded { path: PathBuf::from(file), kind, credit, into: Placement { slot, unit } }
    }

    /// #30: a downloaded IR loads into the target cab (no file dialog, never a NAM block); a
    /// capture goes into the target NAM block, crediting the tone in the preset's notes.
    #[test]
    fn a_tone3000_file_loads_into_the_block_of_its_kind() {
        let ir = load_intent(&loaded("a/4x12.wav", FileKind::Ir, 4, 1));
        assert!(matches!(ir, TonexIntent::LoadIrFile { slot: 4, cab_unit: 1, ref path } if path == "a/4x12.wav"));
        let nam = load_intent(&loaded("a/crunch.nam", FileKind::Nam, 4, 0));
        assert!(matches!(nam, TonexIntent::LoadCaptureWithCredit { slot: 4, nam_unit: 0, ref path, ref credit }
            if path == "a/crunch.nam" && credit == "TONE3000: Plexi by tester (cc-by) https://www.tone3000.com/tones/7"));
        // Only units 0 and 1 and slots 0..15 exist.
        assert!(matches!(load_intent(&loaded("", FileKind::Ir, 40, 3)), TonexIntent::LoadIrFile { slot: 15, cab_unit: 1, .. }));
    }

    /// #30: a download finishing while a cab-IR question is open waits for the answer, and
    /// queued loads keep their order.
    #[test]
    fn downloads_wait_while_a_cab_question_is_open() {
        let mut q = PendingLoads::default();
        q.push(load_intent(&loaded("first.wav", FileKind::Ir, 0, 0)));
        q.push(load_intent(&loaded("second.nam", FileKind::Nam, 1, 1)));
        assert!(q.next(true).is_none());
        assert!(matches!(q.next(false), Some(TonexIntent::LoadIrFile { ref path, .. }) if path == "first.wav"));
        assert!(q.next(true).is_none());
        assert!(matches!(q.next(false), Some(TonexIntent::LoadCaptureWithCredit { ref path, .. }) if path == "second.nam"));
        assert!(q.next(false).is_none());
    }
}
