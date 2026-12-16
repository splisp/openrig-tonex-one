//! "Remove from this computer": a downloaded file and its credit note go to the system's bin, where
//! they can be got back: the Recycle Bin on Windows, the Trash on macOS and Linux (the freedesktop
//! one). Android has no bin: there the files are deleted. Runs on a thread of its own: the shell
//! call can take a moment.

use std::io;
use std::path::Path;

/// Moves `path` to the bin (Android: deletes it).
pub fn to_bin(path: &Path) -> io::Result<()> {
    if cfg!(test) {
        return std::fs::remove_file(path); // tests don't fill the bin
    }
    imp::to_bin(path)
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};

    pub fn to_bin(path: &Path) -> io::Result<()> {
        let abs = std::path::absolute(path)?;
        // pFrom is a list: each name NUL-terminated, the list ends with a second NUL.
        let mut from: Vec<u16> = abs.as_os_str().encode_wide().collect();
        from.extend([0, 0]);
        let mut op = SHFILEOPSTRUCTW {
            hwnd: std::ptr::null_mut(),
            wFunc: FO_DELETE,
            pFrom: from.as_ptr(),
            pTo: std::ptr::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: std::ptr::null(),
        };
        // SAFETY: `op` and the NUL-terminated list it points at live across the call.
        let rc = unsafe { SHFileOperationW(&mut op) };
        if rc != 0 || op.fAnyOperationsAborted != 0 {
            return Err(io::Error::other(format!("the Recycle Bin refused it (code {rc})")));
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::io;
    use std::path::Path;

    pub fn to_bin(path: &Path) -> io::Result<()> {
        let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("no home folder"))?;
        super::move_into(path, &Path::new(&home).join(".Trash")).map(|_| ())
    }
}

#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
mod imp {
    use std::io;
    use std::path::Path;

    /// The freedesktop.org Trash: the file in `files/`, where it came from in `info/`.
    pub fn to_bin(path: &Path) -> io::Result<()> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))
            .ok_or_else(|| io::Error::other("no home folder"))?;
        let trash = data.join("Trash");
        let abs = std::path::absolute(path)?;
        let moved = super::move_into(&abs, &trash.join("files"))?;
        let name = moved.file_name().unwrap_or_default().to_string_lossy().into_owned();
        std::fs::create_dir_all(trash.join("info"))?;
        let info = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", abs.display(), iso_now());
        std::fs::write(trash.join("info").join(format!("{name}.trashinfo")), info)?;
        Ok(())
    }

    fn iso_now() -> String {
        let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
        let (days, rem) = (s.div_euclid(86_400), s.rem_euclid(86_400));
        // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::io;
    use std::path::Path;

    pub fn to_bin(path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }
}

/// Moves `path` into `dir` under a name not taken there yet; returns where it went.
#[cfg(all(unix, not(target_os = "android")))]
fn move_into(path: &Path, dir: &Path) -> io::Result<std::path::PathBuf> {
    std::fs::create_dir_all(dir)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut dest = dir.join(format!("{stem}{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{stem} {n}{ext}"));
        n += 1;
    }
    if std::fs::rename(path, &dest).is_err() {
        // Another volume: copy, then delete.
        std::fs::copy(path, &dest)?;
        std::fs::remove_file(path)?;
    }
    Ok(dest)
}
