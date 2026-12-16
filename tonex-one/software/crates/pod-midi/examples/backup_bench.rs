//! Times Step 2's flash read on a connected pedal, read-only, and compares the two ways:
//!
//! ```text
//! cargo run --release -p pod-midi --example backup_bench -- <out-dir> [verified|legacy|both]
//! ```
//!
//! Writes nothing to the pedal and nothing to OpenRig's backups folder: the images go to
//! `<out-dir>` (one `.bin` per way) and the timings to stdout. Unlike Step 2 it also runs on a
//! pedal with OpenRig installed (a developer's pedal), since it saves no stock backup.

use pod_midi::tonex::{sha256_bytes, sha256_hex, TonexEvent, TonexMidi};
use pod_midi::{tonex_backup, tonex_flash};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_dir = std::path::PathBuf::from(args.get(1).expect("usage: backup_bench <out-dir> [verified|legacy|both]"));
    let which = args.get(2).map(String::as_str).unwrap_or("both");
    // Optional: chunks per request and chunks in flight (default the app's).
    let window = (
        args.get(3).and_then(|v| v.parse().ok()).unwrap_or(tonex_backup::VREQ),
        args.get(4).and_then(|v| v.parse().ok()).unwrap_or(tonex_backup::VINFLIGHT),
    );
    std::fs::create_dir_all(&out_dir).unwrap();

    let mut dev = TonexMidi::connect(Arc::new(|| {}), "OpenRig backup bench").expect("pedal not found");
    let mut fw = None;
    let mut from_flash = None;
    let t = Instant::now();
    while fw.is_none() && t.elapsed() < Duration::from_secs(3) {
        if let Some(TonexEvent::HelloReply(h)) = dev.poll_timeout(Duration::from_millis(50)) {
            fw = Some(h.fw);
            from_flash = Some(h.installed);
        }
    }
    println!("pedal: fw {fw:?}, from flash {from_flash:?}");
    let cancel = AtomicBool::new(false);
    let mut last_stage = String::new();
    let mut last_tenth = -1i32;
    let mut last_print = Instant::now();
    let mut progress = |p: tonex_flash::FlashProgress<'_>| {
        use std::io::Write;
        let stage = p.stage.split(" · ").next().unwrap_or("").to_string();
        let tenth = (p.fraction * 50.0) as i32;
        if stage != last_stage || tenth != last_tenth || last_print.elapsed() >= Duration::from_secs(1) {
            last_print = Instant::now();
            println!("  [{:>6.1}s] {} | {}", t.elapsed().as_secs_f32(), p.stage, p.detail);
            let _ = std::io::stdout().flush();
            last_stage = stage;
            last_tenth = tenth;
        }
    };
    let info = tonex_flash::read_flash_info(&mut dev, "bench", &cancel, &mut progress).expect("flash info");
    println!("flash: {} ({} bytes, OpenRig installed: {})", info.summary(), info.flash_size, info.openrig_installed);

    let mut shas = Vec::new();
    if which == "verified" || which == "both" {
        let t0 = Instant::now();
        println!("window: {} chunks per request, {} in flight", window.0, window.1);
        let r = tonex_backup::read_verified_with(&mut dev, &info, fw, window, &cancel, &mut progress);
        let _ = dev.send_flash_backup_done(matches!(r, Ok(Some(_))));
        match r {
            Ok(Some(r)) => {
                let total = t0.elapsed().as_secs_f32();
                let sha = sha256_hex(&sha256_bytes(&r.data));
                println!(
                    "VERIFIED: total {total:.1}s (check pass {:.1}s, download {:.1}s, {:.0} KB/s), mode {}, \
                     uniform {} of {} chunks, resent {}, weak {}, sha256 {sha}",
                    r.check_s,
                    r.download_s,
                    r.data.len() as f32 / 1024.0 / r.download_s,
                    r.mode,
                    r.uniform,
                    r.data.len() / tonex_backup::VCHUNK,
                    r.resent,
                    r.weak.len()
                );
                for w in &r.weak {
                    println!("  weak: {}", w.describe());
                }
                std::fs::write(out_dir.join("verified.bin"), &r.data).unwrap();
                shas.push(sha);
            }
            Ok(None) => println!("VERIFIED: this firmware doesn't have it"),
            Err(e) => println!("VERIFIED FAILED after {:.1}s: {e}", t0.elapsed().as_secs_f32()),
        }
        std::thread::sleep(Duration::from_millis(500));
        while dev.poll().is_some() {}
    }
    if which == "legacy" || which == "both" {
        let t0 = Instant::now();
        let r = tonex_flash::read_legacy(&mut dev, &info, fw, "bench", fw.unwrap_or((0, 0, 0)), &cancel, &mut progress);
        let _ = dev.send_flash_backup_done(r.is_ok());
        match r {
            Ok(data) => {
                let sha = sha256_hex(&sha256_bytes(&data));
                println!("LEGACY: total {:.1}s, sha256 {sha}", t0.elapsed().as_secs_f32());
                std::fs::write(out_dir.join("legacy.bin"), &data).unwrap();
                shas.push(sha);
            }
            Err(e) => println!("LEGACY FAILED after {:.1}s: {e}", t0.elapsed().as_secs_f32()),
        }
    }
    if shas.len() == 2 {
        println!("{}", if shas[0] == shas[1] { "IMAGES IDENTICAL" } else { "IMAGES DIFFER" });
    }
}
