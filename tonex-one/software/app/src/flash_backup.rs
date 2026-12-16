//! High-speed, 100% Read-Only Verified Stock QSPI Flash Backup UI job wrapper.
//!
//! Runs [`pod_midi::tonex_flash::run_backup`] on a dedicated zero-frame-wait background thread,
//! temporarily borrowing `TonexMidi` and returning it cleanly on finish/cancel.

use crate::sdp::{BUNDLED_FW_VER, BUNDLED_FW_VERSION};
use pod_midi::tonex::TonexMidi;
use pod_midi::tonex_flash;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum BackupStatus {
    Idle,
    Running {
        fraction: f32,
        headline: String,
        detail: String,
    },
    Verified {
        #[allow(dead_code)]
        path: PathBuf,
        sha256_hex: String,
        chip_summary: String,
        #[allow(dead_code)]
        size_bytes: u32,
        elapsed_s: f32,
    },
    /// Saved, but some flash bits read differently from one read to the next (#31): the backup
    /// counts once the user keeps it (`notes`: one line per weak bit).
    NeedsOk {
        path: PathBuf,
        notes: Vec<String>,
    },
    Failed(String),
}

pub struct StockBackupJob {
    shared: Arc<Mutex<BackupStatus>>,
    cancel: Arc<AtomicBool>,
    return_rx: Receiver<TonexMidi>,
    finished: bool,
}

impl StockBackupJob {
    pub fn start(
        mut dev: TonexMidi,
        running_fw: Option<(u8, u8, u8)>,
        ctx: eframe::egui::Context,
    ) -> Self {
        let shared = Arc::new(Mutex::new(BackupStatus::Running {
            fraction: 0.02,
            headline: "Detecting flash chip...".into(),
            detail: "Reading JEDEC ID (read-only)".into(),
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let (return_tx, return_rx) = mpsc::channel();

        let shared_bg = Arc::clone(&shared);
        let cancel_bg = Arc::clone(&cancel);

        std::thread::spawn(move || {
            let mut last_ui = Instant::now() - Duration::from_secs(1);
            let set_status = |st: BackupStatus, force_repaint: bool| {
                if let Ok(mut s) = shared_bg.lock() {
                    *s = st;
                }
                if force_repaint {
                    ctx.request_repaint();
                }
            };

            let backups_dir = pod_store::data_dir().join("backups");
            let result = tonex_flash::run_backup(
                &mut dev,
                &backups_dir,
                running_fw,
                BUNDLED_FW_VERSION,
                BUNDLED_FW_VER,
                &cancel_bg,
                &mut |p| {
                    let now = Instant::now();
                    if now.duration_since(last_ui) >= Duration::from_millis(40) || p.fraction >= 0.99
                    {
                        last_ui = now;
                        set_status(
                            BackupStatus::Running {
                                fraction: p.fraction,
                                headline: p.stage.to_string(),
                                detail: p.detail.to_string(),
                            },
                            true,
                        );
                    }
                },
            );

            match result {
                Ok(out) if !out.weak.is_empty() => {
                    set_status(
                        BackupStatus::NeedsOk {
                            path: out.path,
                            notes: out.weak.iter().map(|w| w.describe()).collect(),
                        },
                        true,
                    );
                }
                Ok(out) => {
                    set_status(
                        BackupStatus::Verified {
                            path: out.path,
                            sha256_hex: out.sha256_hex,
                            chip_summary: out.chip_summary,
                            size_bytes: out.size_bytes,
                            elapsed_s: out.elapsed_s,
                        },
                        true,
                    );
                }
                Err(msg) => {
                    set_status(BackupStatus::Failed(msg), true);
                }
            }

            let _ = return_tx.send(dev);
            ctx.request_repaint();
        });

        Self {
            shared,
            cancel,
            return_rx,
            finished: false,
        }
    }

    pub fn is_running(&self) -> bool {
        !self.finished && matches!(self.status(), BackupStatus::Running { .. })
    }

    pub fn status(&self) -> BackupStatus {
        self.shared
            .lock()
            .map(|s| s.clone())
            .unwrap_or(BackupStatus::Idle)
    }

    pub fn demo_running(fraction: f32, headline: &str, detail: &str) -> Self {
        let (_, return_rx) = mpsc::channel();
        Self {
            shared: Arc::new(Mutex::new(BackupStatus::Running {
                fraction,
                headline: headline.to_string(),
                detail: detail.to_string(),
            })),
            cancel: Arc::new(AtomicBool::new(false)),
            return_rx,
            finished: false,
        }
    }

    /// The user kept (`Verified`) or discarded (`Idle`) a backup waiting for their OK.
    pub fn settle(&self, st: BackupStatus) {
        if let Ok(mut s) = self.shared.lock() {
            *s = st;
        }
    }

    pub fn demo_status(st: BackupStatus) -> Self {
        let (_, return_rx) = mpsc::channel();
        Self { shared: Arc::new(Mutex::new(st)), cancel: Arc::new(AtomicBool::new(false)), return_rx, finished: true }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Returns the `TonexMidi` handle back to `TonexManager` as soon as the worker finishes.
    pub fn try_reclaim_device(&mut self) -> Option<TonexMidi> {
        if self.finished {
            return None;
        }
        if let Ok(dev) = self.return_rx.try_recv() {
            self.finished = true;
            return Some(dev);
        }
        None
    }
}
