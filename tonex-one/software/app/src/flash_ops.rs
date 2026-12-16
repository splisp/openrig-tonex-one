//! Verified QSPI Flash Install and Stock Restore UI job wrapper.
//!
//! Runs [`pod_midi::tonex_flash::run_install`] / [`pod_midi::tonex_flash::run_restore`] on a
//! dedicated zero-frame-wait worker thread, borrowing `TonexMidi` cleanly until finish/cancel.

use crate::sdp::{
    BUNDLED_BOOT_STUB, BUNDLED_COLD_BIN, BUNDLED_FW_BIN, BUNDLED_FW_VER, BUNDLED_FW_VERSION,
    BUNDLED_NAMB_BIN,
};
use pod_midi::tonex::TonexMidi;
use pod_midi::tonex_flash::{self, BundledImages};
pub use pod_midi::tonex_flash::validate_stock_backup_file;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn bundled_images() -> BundledImages<'static> {
    BundledImages {
        boot_stub: BUNDLED_BOOT_STUB,
        fw_bin: BUNDLED_FW_BIN,
        cold_bin: BUNDLED_COLD_BIN,
        namb_bin: BUNDLED_NAMB_BIN,
        fw_version: BUNDLED_FW_VERSION,
        fw_ver: BUNDLED_FW_VER,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlashOpKind {
    InstallOpenRig,
    RestoreStock(PathBuf),
}

#[derive(Debug, Clone)]
pub enum FlashOpStatus {
    Idle,
    Running {
        kind: FlashOpKind,
        fraction: f32,
        headline: String,
        detail: String,
    },
    Done {
        kind: FlashOpKind,
        summary: String,
        sha256_hex: String,
        #[allow(dead_code)]
        rebooted: bool,
    },
    Failed {
        kind: FlashOpKind,
        error: String,
    },
}

pub struct FlashOpJob {
    shared: Arc<Mutex<FlashOpStatus>>,
    cancel: Arc<AtomicBool>,
    return_rx: Receiver<Option<TonexMidi>>,
    finished: bool,
}

impl FlashOpJob {
    pub fn failed(kind: FlashOpKind, error: String) -> Self {
        let (_, return_rx) = mpsc::channel();
        Self {
            shared: Arc::new(Mutex::new(FlashOpStatus::Failed { kind, error })),
            cancel: Arc::new(AtomicBool::new(false)),
            return_rx,
            finished: true,
        }
    }

    pub fn start(kind: FlashOpKind, mut dev: TonexMidi, ctx: eframe::egui::Context) -> Self {
        let (init_headline, init_detail) = match &kind {
            FlashOpKind::InstallOpenRig => (
                format!("Preparing OpenRig {BUNDLED_FW_VERSION} install..."),
                "Reading verified QSPI FCB from pedal".to_string(),
            ),
            FlashOpKind::RestoreStock(_) => (
                "Verifying stock backup file...".to_string(),
                "Checking SHA-256 before writing flash".to_string(),
            ),
        };
        let shared = Arc::new(Mutex::new(FlashOpStatus::Running {
            kind: kind.clone(),
            fraction: 0.02,
            headline: init_headline,
            detail: init_detail,
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let (return_tx, return_rx) = mpsc::channel();

        let shared_bg = Arc::clone(&shared);
        let cancel_bg = Arc::clone(&cancel);

        std::thread::spawn(move || {
            let mut last_ui = Instant::now() - Duration::from_secs(1);
            let set_status = |st: FlashOpStatus, force_repaint: bool| {
                if let Ok(mut s) = shared_bg.lock() {
                    *s = st;
                }
                if force_repaint {
                    ctx.request_repaint();
                }
            };

            let mut on_progress = |p: tonex_flash::FlashProgress<'_>| {
                let now = Instant::now();
                if now.duration_since(last_ui) >= Duration::from_millis(40) || p.fraction >= 0.99 {
                    last_ui = now;
                    set_status(
                        FlashOpStatus::Running {
                            kind: kind.clone(),
                            fraction: p.fraction,
                            headline: p.stage.to_string(),
                            detail: p.detail.to_string(),
                        },
                        true,
                    );
                }
            };

            let op_res = match &kind {
                FlashOpKind::InstallOpenRig => {
                    tonex_flash::run_install(&mut dev, &bundled_images(), &cancel_bg, &mut on_progress)
                }
                FlashOpKind::RestoreStock(path) => tonex_flash::run_restore(
                    &mut dev,
                    path,
                    BUNDLED_FW_VERSION,
                    &cancel_bg,
                    &mut on_progress,
                ),
            };

            match op_res {
                Ok(out) => {
                    set_status(
                        FlashOpStatus::Done {
                            kind: kind.clone(),
                            summary: out.summary,
                            sha256_hex: out.sha256_hex,
                            rebooted: out.rebooted,
                        },
                        true,
                    );
                    if out.rebooted {
                        drop(dev);
                        let _ = return_tx.send(None);
                    } else {
                        let _ = return_tx.send(Some(dev));
                    }
                }
                Err(error) => {
                    set_status(
                        FlashOpStatus::Failed {
                            kind: kind.clone(),
                            error,
                        },
                        true,
                    );
                    let _ = return_tx.send(Some(dev));
                }
            }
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
        !self.finished && matches!(self.status(), FlashOpStatus::Running { .. })
    }

    pub fn status(&self) -> FlashOpStatus {
        self.shared
            .lock()
            .map(|s| s.clone())
            .unwrap_or(FlashOpStatus::Idle)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Returns `Some(Some(dev))` if the worker finished without rebooting, `Some(None)` if the
    /// pedal rebooted cleanly (handle dropped), or `None` if still running or already reclaimed.
    pub fn try_reclaim_device(&mut self) -> Option<Option<TonexMidi>> {
        if self.finished {
            return None;
        }
        if let Ok(maybe_dev) = self.return_rx.try_recv() {
            self.finished = true;
            return Some(maybe_dev);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pod_midi::tonex_flash::{
        build_openrig_qspi_image, COLD_MAX_LEN, COLD_OFFSET, FW_MAX_LEN, FW_SLOT_OFFSET,
        FW_SLOT_SIZE, NAMB_OFFSET,
    };

    /// The installed image: boot_meta points at the firmware and default capture where they are,
    /// and the bundled firmware fits the 136 KB slot and the RAM code region.
    #[test]
    fn install_image_layout_matches_boot_meta() {
        let fcb = [0u8; 512];
        let img = build_openrig_qspi_image(&fcb, &bundled_images()).expect("bundled firmware fits");
        assert_eq!(img.len(), 0x4_8000);
        let u32_at = |o: usize| u32::from_le_bytes(img[o..o + 4].try_into().unwrap());
        assert_eq!(u32_at(0x2080), 0x4742_524F); // "ORBG"
        assert_eq!(u32_at(0x2084), 0x6000_3000); // firmware in flash
        assert_eq!(u32_at(0x2088), 0x2022_0040); // firmware in RAM
        assert_eq!(u32_at(0x208C) as usize, (BUNDLED_FW_BIN.len() + 3) & !3);
        assert_eq!(u32_at(0x2090), 0x6002_5000); // default capture in flash
        assert_eq!(
            &img[FW_SLOT_OFFSET..FW_SLOT_OFFSET + BUNDLED_FW_BIN.len()],
            BUNDLED_FW_BIN
        );
        assert_eq!(
            &img[NAMB_OFFSET..NAMB_OFFSET + BUNDLED_NAMB_BIN.len()],
            BUNDLED_NAMB_BIN
        );
        assert_eq!(
            &img[COLD_OFFSET..COLD_OFFSET + BUNDLED_COLD_BIN.len()],
            BUNDLED_COLD_BIN
        );
        assert!(BUNDLED_FW_BIN.len() <= FW_MAX_LEN && FW_MAX_LEN <= FW_SLOT_SIZE);
        assert!(BUNDLED_COLD_BIN.len() <= COLD_MAX_LEN);
        assert!(FW_SLOT_OFFSET + BUNDLED_FW_BIN.len() <= NAMB_OFFSET);
        assert!(NAMB_OFFSET + BUNDLED_NAMB_BIN.len() <= COLD_OFFSET);
    }
}
