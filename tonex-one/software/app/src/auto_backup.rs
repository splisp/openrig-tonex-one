//! Automatic pre-update full backups of all ToneX One setlists, presets, and settings.
//!
//! Delegates snapshot layout, deduplication, and pruning to [`openrig_core::auto_backup`].

use crate::tonex_bundle::{export_full_backup, BundlePayload};
use anyhow::{anyhow, Result};
use openrig_core::auto_backup as core_ab;
use std::path::{Path, PathBuf};

const TXBACKUP_NAME: &str = "ToneX-One-Full-Backup.txbackup";

/// Top-level JSON settings files inside `data_dir` copied verbatim into every auto-backup.
const SETTINGS_FILES: &[&str] = &[
    "tonex_presets.json",
    "tonex_fx_favorites.json",
    "key_mappings.json",
    "tonex_window_state.ui.json",
    "tonex_window_state.json",
];
const SETTINGS_DIRS: &[&str] = &["midi"];

pub fn auto_backup_root(data_dir: &Path) -> PathBuf {
    core_ab::root(data_dir)
}

fn with_snapshot<R>(
    data_dir: &Path,
    app_ver: &str,
    payload: Option<BundlePayload>,
    run: impl FnOnce(core_ab::Snapshot<'_>) -> Result<R, String>,
) -> Result<R> {
    let state = payload
        .as_ref()
        .and_then(|p| serde_json::to_vec(p).ok())
        .unwrap_or_default();
    let has_payload = payload.is_some();
    let mut payload = payload;
    let mut bundle_err: Option<anyhow::Error> = None;
    let mut write_bundle = |dir: &Path| -> Result<String, String> {
        let Some(p) = payload.take() else {
            return Ok(TXBACKUP_NAME.to_string());
        };
        match export_full_backup(&dir.join(TXBACKUP_NAME), p) {
            Ok(_) => Ok(TXBACKUP_NAME.to_string()),
            Err(e) => {
                let msg = e.to_string();
                bundle_err = Some(e);
                Err(msg)
            }
        }
    };
    let snap = core_ab::Snapshot {
        data_dir,
        app_version: app_ver,
        files: SETTINGS_FILES,
        dirs: SETTINGS_DIRS,
        state: &state,
        write_bundle: if has_payload {
            Some(&mut write_bundle)
        } else {
            None
        },
    };
    let res = run(snap).map_err(|e| anyhow!("{e}"))?;
    if let Some(e) = bundle_err {
        return Err(e);
    }
    Ok(res)
}

/// Runs once on startup before any bank migration/save: if `tonex_presets.json` exists and the
/// app version changed since the last recorded run, writes a `pre-app-upgrade` full backup.
pub fn snapshot_on_app_version_change(
    data_dir: &Path,
    current_ver: &str,
    payload: Option<BundlePayload>,
) -> Result<Option<PathBuf>> {
    let has_bank = data_dir.join("tonex_presets.json").exists();
    with_snapshot(data_dir, current_ver, payload, |snap| {
        core_ab::on_version_change(snap, has_bank)
    })
}

/// Creates a full timestamped backup of all setlists and settings under `<data_dir>/backups/auto/`.
/// Returns `Ok(None)` when the exact same content was already backed up in the most recent snapshot.
pub fn create_snapshot(
    data_dir: &Path,
    app_ver: &str,
    reason: &str,
    payload: Option<BundlePayload>,
) -> Result<Option<PathBuf>> {
    with_snapshot(data_dir, app_ver, payload, |snap| {
        core_ab::create(snap, reason)
    })
}

/// Opens `<data_dir>/backups/auto/` in the OS file manager.
pub fn open_folder(data_dir: &Path) -> Result<PathBuf> {
    core_ab::open_folder(data_dir).map_err(|e| anyhow!("{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tonex::TonexSetlist;
    use crate::tonex_bundle::import_bundle;
    use pod_midi::tonex::{TonexKnobMap, TonexKnobTarget};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openrig_auto_backup_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_payload(nam_path: Option<String>) -> BundlePayload {
        let mut slots = vec![crate::tonex::TonexPreset::default(); 16];
        slots[0].name = "Clean 12-Str".into();
        slots[0].capture_path = nam_path;
        let sl = TonexSetlist {
            name: "Live Rig".into(),
            slots,
        };
        let mut gk = TonexKnobMap::default();
        gk.layers[0][0] = Some(TonexKnobTarget { block: 2, pidx: 0 });
        BundlePayload::FullBackup {
            setlists: vec![sl],
            active_setlist: 0,
            fx_favorites: Vec::new(),
            vol_follow_knob: true,
            hp_boost_cc: 42,
            input_trim_cc: 68,
            stomp_mode: 2,
            ab_slot_a: 0,
            ab_slot_b: 3,
            ext_count: 6,
            ext_led_mode: 1,
            ext_bank_colors: [0, 1, 2, 3],
            ext_slots: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
            trails_enabled: true,
            tuner_hold_enabled: true,
            tuner_mute: true,
            auto_level_nam: true,
            stomp_hold_action: 1,
            stomp_lock_mask: 0x0080,
            global_knobs: gk,
        }
    }

    #[test]
    fn snapshot_backs_up_all_setlists_settings_midi_and_restorable_txbackup() {
        let dir = make_temp_dir("full");
        std::fs::write(dir.join("tonex_presets.json"), r#"{"active_setlist":0}"#).unwrap();
        std::fs::write(dir.join("tonex_fx_favorites.json"), "[]").unwrap();
        std::fs::write(dir.join("key_mappings.json"), r#"{"keys":[]}"#).unwrap();
        std::fs::write(dir.join("tonex_window_state.ui.json"), r#"{"zoom":1.0}"#).unwrap();
        std::fs::create_dir_all(dir.join("midi")).unwrap();
        std::fs::write(dir.join("midi").join("apc_mini.json"), r#"{"entries":[1]}"#).unwrap();
        let fake_nam = dir.join("test_amp.nam");
        std::fs::write(&fake_nam, br#"{"architecture": "WaveNet", "weights": [12345]}"#).unwrap();

        let snap = create_snapshot(
            &dir,
            "1.4.48",
            "pre-fw-install",
            Some(sample_payload(Some(fake_nam.to_string_lossy().into_owned()))),
        )
        .unwrap()
        .expect("expected snapshot dir");

        assert!(snap.join("tonex_presets.json").is_file());
        assert!(snap.join("tonex_fx_favorites.json").is_file());
        assert!(snap.join("key_mappings.json").is_file());
        assert!(snap.join("tonex_window_state.ui.json").is_file());
        assert!(snap.join("midi").join("apc_mini.json").is_file());
        assert!(snap.join("manifest.txt").is_file());

        let bundle_path = snap.join(TXBACKUP_NAME);
        assert!(bundle_path.is_file());
        let (restored, unpacked) = import_bundle(&bundle_path).unwrap();
        assert_eq!(unpacked, 1, "embedded NAM asset should unpack cleanly");
        match restored {
            BundlePayload::FullBackup {
                setlists,
                hp_boost_cc,
                stomp_hold_action,
                stomp_lock_mask,
                global_knobs,
                ..
            } => {
                assert_eq!(setlists.len(), 1);
                assert_eq!(setlists[0].name, "Live Rig");
                assert_eq!(setlists[0].slots[0].name, "Clean 12-Str");
                assert_eq!(hp_boost_cc, 42);
                assert_eq!(stomp_hold_action, 1);
                assert_eq!(stomp_lock_mask, 0x0080);
                assert_eq!(
                    global_knobs.layers[0][0],
                    Some(TonexKnobTarget { block: 2, pidx: 0 })
                );
            }
            _ => panic!("expected FullBackup payload"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_deduplicates_identical_state_and_creates_new_on_change() {
        let dir = make_temp_dir("dedup");
        std::fs::write(dir.join("tonex_presets.json"), r#"{"v":1}"#).unwrap();

        let first = create_snapshot(&dir, "1.4.48", "pre-fw-boot", Some(sample_payload(None))).unwrap();
        assert!(first.is_some());

        // Identical content immediately afterwards skips duplicate creation.
        let second = create_snapshot(&dir, "1.4.48", "pre-fw-install", Some(sample_payload(None))).unwrap();
        assert!(second.is_none());

        // Changing a setting produces a fresh snapshot.
        std::fs::write(dir.join("tonex_presets.json"), r#"{"v":2}"#).unwrap();
        let third = create_snapshot(&dir, "1.4.48", "pre-fw-install", Some(sample_payload(None))).unwrap();
        assert!(third.is_some());
        assert_eq!(core_ab::snapshot_dirs(&auto_backup_root(&dir)).len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_version_change_triggers_once_per_version() {
        let dir = make_temp_dir("ver");
        std::fs::write(dir.join("tonex_presets.json"), r#"{"bank":"old"}"#).unwrap();

        let s1 = snapshot_on_app_version_change(&dir, "1.4.48", Some(sample_payload(None))).unwrap();
        assert!(s1.is_some(), "first launch on new version should auto-backup");

        // Same version relaunch does nothing.
        let s2 = snapshot_on_app_version_change(&dir, "1.4.48", Some(sample_payload(None))).unwrap();
        assert!(s2.is_none(), "same version relaunch must not create another backup");

        // Next version with modified presets triggers a new backup.
        std::fs::write(dir.join("tonex_presets.json"), r#"{"bank":"updated"}"#).unwrap();
        let s3 = snapshot_on_app_version_change(&dir, "1.4.49", Some(sample_payload(None))).unwrap();
        assert!(s3.is_some(), "upgrading to v1.4.49 should auto-backup");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_keeps_newest_twenty_snapshots() {
        let dir = make_temp_dir("prune");
        let root = auto_backup_root(&dir);
        std::fs::create_dir_all(&root).unwrap();
        for i in 0..24u32 {
            let p = root.join(format!("20261207-1200{i:02}_v1.4.48_test"));
            std::fs::create_dir_all(&p).unwrap();
        }
        std::fs::write(dir.join("tonex_presets.json"), r#"{"v":25}"#).unwrap();
        let created = create_snapshot(&dir, "1.4.48", "prune-check", None).unwrap();
        assert!(created.is_some());
        let kept = core_ab::snapshot_dirs(&root);
        assert_eq!(kept.len(), core_ab::KEEP);
        assert!(kept[0]
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("20261207-120005"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
