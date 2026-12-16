//! Shared persistence for remembered ignored host MIDI controller ports (`#37`), stored in
//! `<data_dir>/midi/controller_selection.json` so v1 and unified OpenRig apps share the exact
//! same user choices across restarts.

use std::path::Path;

use crate::store;

pub const CONTROLLER_SELECTION_FILE: &str = "controller_selection.json";

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct ControllerSelectionFile {
    #[serde(default)]
    ignored_ports: Vec<String>,
}

/// Loads the list of MIDI input port names the user chose to ignore.
pub fn load_ignored_ports(midi_dir: &Path) -> Vec<String> {
    let path = midi_dir.join(CONTROLLER_SELECTION_FILE);
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<ControllerSelectionFile>(&text)
        .map(|p| p.ignored_ports)
        .unwrap_or_default()
}

/// Saves the list of ignored MIDI input port names atomically.
pub fn save_ignored_ports(midi_dir: &Path, ignored_ports: &[String]) {
    let _ = std::fs::create_dir_all(midi_dir);
    let path = midi_dir.join(CONTROLLER_SELECTION_FILE);
    let data = ControllerSelectionFile {
        ignored_ports: ignored_ports.to_vec(),
    };
    if let Ok(json) = serde_json::to_string_pretty(&data) {
        let _ = store::write_atomic(&path, json.as_bytes());
    }
}

/// Adds or removes `port_name` from `ignored_ports`. Returns `true` if the list changed.
pub fn set_ignored(ignored_ports: &mut Vec<String>, port_name: &str, ignored: bool) -> bool {
    if ignored {
        if ignored_ports.iter().any(|p| p == port_name) {
            return false;
        }
        ignored_ports.push(port_name.to_string());
        true
    } else if let Some(pos) = ignored_ports.iter().position(|p| p == port_name) {
        ignored_ports.remove(pos);
        true
    } else {
        false
    }
}
