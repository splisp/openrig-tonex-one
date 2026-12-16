//! Shared cross-platform HTTP helpers used by `updater` and `support`:
//! WinHTTP on Windows, `curl` on macOS/Linux, and `platform::http` (`HttpURLConnection`) on Android.

#[cfg(not(any(target_os = "linux", target_os = "android")))]
use std::path::Path;

#[cfg(windows)]
const DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;

#[cfg(windows)]
struct Url {
    secure: bool,
    host: String,
    port: u16,
    path: String,
}

#[cfg(windows)]
impl Url {
    fn parse(url: &str) -> Result<Url, String> {
        let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(format!("Unsupported URL scheme: {url}"));
        };
        let (authority, path) = rest
            .find(['/', '?'])
            .map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
        let path = if path.starts_with('?') {
            format!("/{path}")
        } else {
            path.to_string()
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !h.is_empty() => (
                h,
                p.parse().map_err(|_| format!("Invalid port in URL: {url}"))?,
            ),
            _ => (authority, if secure { 443 } else { 80 }),
        };
        if host.is_empty() {
            return Err(format!("Missing host in URL: {url}"));
        }
        Ok(Url {
            secure,
            host: host.to_string(),
            port,
            path,
        })
    }
}

#[cfg(windows)]
mod imp {
    use super::{Url, DOWNLOAD_CHUNK_BYTES};
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::{BufWriter, Write};
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER};
    use windows_sys::Win32::Networking::WinHttp::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn check(h: *mut c_void, what: &str) -> Result<Handle, String> {
        if h.is_null() {
            Err(last(what))
        } else {
            Ok(Handle(h))
        }
    }

    fn last(what: &str) -> String {
        let e = unsafe { GetLastError() };
        match e {
            12002 => format!("{what}: connection timed out"),
            12007 => format!("{what}: couldn't reach host (offline?)"),
            12029 => format!("{what}: couldn't connect to server"),
            12175 => format!("{what}: TLS/SSL certificate error"),
            _ => format!("{what} failed (WinHTTP error {e})"),
        }
    }

    unsafe fn query_header_string(request: *mut c_void, which: u32) -> Option<String> {
        let mut size = 0u32;
        WinHttpQueryHeaders(request, which, null(), null_mut(), &mut size, null_mut());
        if GetLastError() != ERROR_INSUFFICIENT_BUFFER || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        if WinHttpQueryHeaders(
            request,
            which,
            null(),
            buf.as_mut_ptr().cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..size as usize / 2]))
    }

    fn open_and_send(
        url: &Url,
        user_agent: &str,
        headers: &[(&str, &str)],
        timeout_ms: i32,
    ) -> Result<(Handle, Handle, Handle, u16, u64), String> {
        let agent = wide(user_agent);
        unsafe {
            let session = check(
                WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    null(),
                    null(),
                    0,
                ),
                "WinHttpOpen",
            )?;
            WinHttpSetTimeouts(
                session.0,
                timeout_ms,
                timeout_ms,
                timeout_ms.max(30_000),
                timeout_ms.max(60_000),
            );
            let host = wide(&url.host);
            let connect = check(
                WinHttpConnect(session.0, host.as_ptr(), url.port, 0),
                "connect",
            )?;
            let (verb, path) = (wide("GET"), wide(&url.path));
            let flags = if url.secure { WINHTTP_FLAG_SECURE } else { 0 };
            let request = check(
                WinHttpOpenRequest(
                    connect.0,
                    verb.as_ptr(),
                    path.as_ptr(),
                    null(),
                    null(),
                    null(),
                    flags,
                ),
                "open request",
            )?;

            let policy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
            WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&policy as *const u32).cast(),
                4,
            );

            let mut header_text = String::new();
            for &(k, v) in headers {
                header_text.push_str(k);
                header_text.push_str(": ");
                header_text.push_str(v);
                header_text.push_str("\r\n");
            }
            let header_w = wide(&header_text);
            let (hp, hl) = if header_text.is_empty() {
                (null(), 0)
            } else {
                (header_w.as_ptr(), u32::MAX)
            };

            if WinHttpSendRequest(request.0, hp, hl, null(), 0, 0, 0) == 0 {
                return Err(last("send"));
            }
            if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
                return Err(last("response"));
            }

            let mut status = 0u32;
            let mut size = 4u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status as *mut u32).cast(),
                &mut size,
                null_mut(),
            );
            let content_len = query_header_string(request.0, WINHTTP_QUERY_CONTENT_LENGTH)
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0);

            Ok((session, connect, request, status as u16, content_len))
        }
    }

    pub fn get_bytes(
        url: &str,
        user_agent: &str,
        headers: &[(&str, &str)],
        timeout_ms: i32,
        max_bytes: Option<usize>,
    ) -> Result<(u16, Vec<u8>), String> {
        let parsed = Url::parse(url)?;
        let (_session, _connect, request, status, _content_len) =
            open_and_send(&parsed, user_agent, headers, timeout_ms)?;
        let mut out = Vec::new();
        let mut buf = vec![0u8; DOWNLOAD_CHUNK_BYTES];
        loop {
            let mut read = 0u32;
            if unsafe {
                WinHttpReadData(
                    request.0,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut read,
                )
            } == 0
            {
                return Err(last("read"));
            }
            if read == 0 {
                break;
            }
            let n = read as usize;
            if let Some(limit) = max_bytes {
                if out.len().saturating_add(n) > limit {
                    return Err(format!("response exceeded {limit} byte limit"));
                }
            }
            out.extend_from_slice(&buf[..n]);
        }
        Ok((status, out))
    }

    pub fn download_to_file(
        url: &str,
        user_agent: &str,
        dst: &Path,
        expected_size: u64,
        mut on_progress: impl FnMut(u64, u64),
    ) -> Result<u64, String> {
        let parsed = Url::parse(url)?;
        let (_session, _connect, request, status, content_len) =
            open_and_send(&parsed, user_agent, &[], 10_000)?;
        if !(200..300).contains(&status) {
            return Err(format!("Download failed (HTTP {status})."));
        }
        let total = if content_len > 0 { content_len } else { expected_size };
        let file = File::create(dst)
            .map_err(|e| format!("Could not open staging file for writing: {e}"))?;
        let mut writer = BufWriter::new(file);
        let mut buf = vec![0u8; DOWNLOAD_CHUNK_BYTES];
        let mut downloaded = 0u64;

        on_progress(0, total);
        loop {
            let mut read = 0u32;
            if unsafe {
                WinHttpReadData(
                    request.0,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut read,
                )
            } == 0
            {
                return Err(last("download read"));
            }
            if read == 0 {
                break;
            }
            writer
                .write_all(&buf[..read as usize])
                .map_err(|e| format!("Failed writing staged update: {e}"))?;
            downloaded += read as u64;
            on_progress(downloaded, total.max(downloaded));
        }
        writer
            .flush()
            .map_err(|e| format!("Failed flushing staged update: {e}"))?;
        Ok(downloaded)
    }
}

#[cfg(target_os = "android")]
mod imp {
    use crate::platform::http::{http_get, HttpRequest};
    use std::time::Duration;

    pub fn get_bytes(
        url: &str,
        user_agent: &str,
        headers: &[(&str, &str)],
        timeout_ms: i32,
        max_bytes: Option<usize>,
    ) -> Result<(u16, Vec<u8>), String> {
        let dur = Duration::from_millis(timeout_ms.max(1000) as u64);
        let mut req = HttpRequest::new(url)
            .user_agent(user_agent)
            .timeouts(dur, dur.max(Duration::from_secs(10)));
        if let Some(limit) = max_bytes {
            req = req.max_bytes(limit);
        }
        for &(k, v) in headers {
            req = req.header(k, v);
        }
        let resp = http_get(&req)?;
        Ok((resp.status, resp.body))
    }
}

#[cfg(all(not(windows), not(target_os = "android")))]
mod imp {
    #[cfg(not(target_os = "linux"))]
    use std::path::Path;
    use std::process::Command;

    pub fn get_bytes(
        url: &str,
        user_agent: &str,
        headers: &[(&str, &str)],
        timeout_ms: i32,
        max_bytes: Option<usize>,
    ) -> Result<(u16, Vec<u8>), String> {
        let secs = ((timeout_ms.max(1000) + 999) / 1000).to_string();
        let mut cmd = Command::new("curl");
        cmd.args(["-sS", "-L", "--max-time", &secs, "-A", user_agent, "-w", "\n%{http_code}"]);
        if let Some(limit) = max_bytes {
            cmd.args(["--max-filesize", &limit.to_string()]);
        }
        for &(k, v) in headers {
            cmd.arg("-H").arg(format!("{k}: {v}"));
        }
        cmd.arg(url);
        let out = cmd
            .output()
            .map_err(|e| format!("Failed to invoke curl: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                format!("curl exited with {}", out.status)
            } else {
                err
            });
        }
        let bytes = out.stdout;
        let split = bytes
            .iter()
            .rposition(|&b| b == b'\n')
            .ok_or_else(|| "Malformed HTTP status from curl".to_string())?;
        let status: u16 = std::str::from_utf8(&bytes[split + 1..])
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(|| "Invalid HTTP status code from curl".to_string())?;
        let body = bytes[..split].to_vec();
        if let Some(limit) = max_bytes {
            if body.len() > limit {
                return Err(format!("response exceeded {limit} byte limit"));
            }
        }
        Ok((status, body))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    pub fn download_to_file(
        _url: &str,
        _user_agent: &str,
        _dst: &Path,
        _expected_size: u64,
        _on_progress: impl FnMut(u64, u64),
    ) -> Result<u64, String> {
        Err("Automatic self-update is not supported on this platform.".into())
    }

    #[cfg(target_os = "macos")]
    pub fn download_to_file(
        url: &str,
        user_agent: &str,
        dst: &Path,
        expected_size: u64,
        mut on_progress: impl FnMut(u64, u64),
    ) -> Result<u64, String> {
        use std::process::Stdio;
        use std::time::Duration;
        let mut child = Command::new("/usr/bin/curl")
            .args([
                "-sS", "-f", "-L", "--proto", "=https", "--proto-redir", "=https", "--max-time",
                "600", "-A",
            ])
            .arg(user_agent)
            .arg("-o")
            .arg(dst)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to invoke curl: {e}"))?;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| format!("curl wait: {e}"))? {
                break status;
            }
            let done = std::fs::metadata(dst).map_or(0, |m| m.len());
            on_progress(done, expected_size);
            std::thread::sleep(Duration::from_millis(100));
        };
        if !status.success() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                use std::io::Read;
                let _ = e.read_to_string(&mut err);
            }
            let err = err.trim();
            return Err(if err.is_empty() {
                format!("Download failed (curl exited with {status})")
            } else {
                format!("Download failed: {err}")
            });
        }
        let done = std::fs::metadata(dst)
            .map_err(|e| format!("Downloaded file missing: {e}"))?
            .len();
        on_progress(done, done.max(expected_size));
        Ok(done)
    }
}

pub(crate) fn get_bytes(
    url: &str,
    user_agent: &str,
    headers: &[(&str, &str)],
    timeout_ms: i32,
    max_bytes: Option<usize>,
) -> Result<(u16, Vec<u8>), String> {
    imp::get_bytes(url, user_agent, headers, timeout_ms, max_bytes)
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(crate) fn download_to_file(
    url: &str,
    user_agent: &str,
    dst: &Path,
    expected_size: u64,
    on_progress: impl FnMut(u64, u64),
) -> Result<u64, String> {
    imp::download_to_file(url, user_agent, dst, expected_size, on_progress)
}
