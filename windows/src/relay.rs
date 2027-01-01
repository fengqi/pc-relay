use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_RECEIVE_TIMEOUT, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption,
};
use windows::core::{PCWSTR, w};

use crate::ble::{EnvelopeCallback, StatusCallback};
use crate::config::{AppConfig, percent_encode};

#[derive(Deserialize)]
struct RelayEventDto {
    envelope: String,
}

struct HandleSlot(Mutex<Option<usize>>);

impl HandleSlot {
    fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn set(&self, handle: *mut c_void) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *g = Some(handle as usize);
    }

    /// Atomically takes and closes the active request handle exactly once,
    /// also unblocking any in-flight `WinHttpReadData` immediately.
    fn close_active(&self) {
        let raw = {
            let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
            g.take()
        };
        if let Some(addr) = raw {
            unsafe {
                let _ = WinHttpCloseHandle(addr as *mut c_void);
            }
        }
    }
}

struct ActiveRun {
    stop_flag: Arc<AtomicBool>,
    active_req: Arc<HandleSlot>,
}

pub struct RelayClient {
    current: Mutex<Option<ActiveRun>>,
    last_config: Mutex<Option<AppConfig>>,
    on_envelope: EnvelopeCallback,
    on_status: StatusCallback,
}

impl RelayClient {
    pub fn new(on_envelope: EnvelopeCallback, on_status: StatusCallback) -> Self {
        Self {
            current: Mutex::new(None),
            last_config: Mutex::new(None),
            on_envelope,
            on_status,
        }
    }

    pub fn start(&self, config: AppConfig) {
        self.stop_internal();
        {
            let mut last = self.last_config.lock().unwrap_or_else(|e| e.into_inner());
            *last = Some(config.clone());
        }

        if !config.relay_enabled {
            (self.on_status)("已关闭".to_string());
            return;
        }
        if config.relay_url.trim().is_empty() {
            (self.on_status)("未配置地址".to_string());
            return;
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let active_req = Arc::new(HandleSlot::new());

        {
            let mut cur = self.current.lock().unwrap_or_else(|e| e.into_inner());
            *cur = Some(ActiveRun {
                stop_flag: Arc::clone(&stop_flag),
                active_req: Arc::clone(&active_req),
            });
        }

        let on_envelope = Arc::clone(&self.on_envelope);
        let on_status = Arc::clone(&self.on_status);
        std::thread::spawn(move || {
            run_loop(config, stop_flag, active_req, on_envelope, on_status);
        });
    }

    pub fn stop(&self) {
        self.stop_internal();
        *self.last_config.lock().unwrap_or_else(|e| e.into_inner()) = None;
        (self.on_status)("已关闭".to_string());
    }

    pub fn reconnect_if_running(&self) {
        let cfg = self
            .last_config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(cfg) = cfg
            && cfg.relay_enabled
        {
            self.start(cfg);
        }
    }

    fn stop_internal(&self) {
        let prev = self.current.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(run) = prev {
            run.stop_flag.store(true, Ordering::SeqCst);
            run.active_req.close_active();
        }
    }
}

impl Drop for RelayClient {
    fn drop(&mut self) {
        self.stop_internal();
    }
}

struct ParsedUrl {
    secure: bool,
    host: String,
    port: u16,
    base_path: String,
}

fn parse_base_url(raw: &str) -> Option<ParsedUrl> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (secure, rest) = if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://") {
        (true, &trimmed[8..])
    } else if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://") {
        (false, &trimmed[7..])
    } else {
        return None;
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return None;
    }

    let default_port = if secure { 443 } else { 80 };
    let (host, port) = if authority.starts_with('[') {
        // IPv6 literal, e.g. [::1]:8080
        let end = authority.find(']')?;
        let h = &authority[1..end];
        let p = authority[end + 1..]
            .strip_prefix(':')
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(default_port);
        (h.to_string(), p)
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        let p = p_str.parse::<u16>().ok()?;
        (h.to_string(), p)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() {
        return None;
    }

    Some(ParsedUrl {
        secure,
        host,
        port,
        base_path: path.trim_end_matches('/').to_string(),
    })
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct WinHttpGuard(*mut c_void);
impl Drop for WinHttpGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn run_loop(
    config: AppConfig,
    stop_flag: Arc<AtomicBool>,
    active_req: Arc<HandleSlot>,
    on_envelope: EnvelopeCallback,
    on_status: StatusCallback,
) {
    let Some(parsed) = parse_base_url(&config.relay_url) else {
        on_status("地址无效".to_string());
        return;
    };

    let path = format!(
        "{}/v1/channels/{}/stream?device={}",
        parsed.base_path,
        percent_encode(&config.channel_id),
        percent_encode(&config.device_name),
    );
    let host_w = to_wide(&parsed.host);
    let path_w = to_wide(&path);

    let mut headers = String::from("Accept: text/event-stream\r\nCache-Control: no-cache\r\n");
    let token = config.relay_token.trim();
    if !token.is_empty() {
        headers.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    let headers_w = to_wide(&headers);

    let mut backoff_secs: u64 = 1;

    while !stop_flag.load(Ordering::SeqCst) {
        on_status("连接中...".to_string());

        let outcome = stream_once(
            parsed.secure,
            &host_w,
            parsed.port,
            &path_w,
            &headers_w,
            &stop_flag,
            &active_req,
            &on_envelope,
            &on_status,
        );

        if stop_flag.load(Ordering::SeqCst) {
            return;
        }

        match outcome {
            StreamOutcome::HttpStatus(code) => {
                on_status(format!("HTTP {code}"));
            }
            StreamOutcome::ConnectedThenDropped => {
                backoff_secs = 1;
                on_status(format!("断开重连中 ({backoff_secs}s)"));
            }
            StreamOutcome::Failed => {
                on_status(format!("断开重连中 ({backoff_secs}s)"));
            }
        }

        sleep_interruptible(Duration::from_secs(backoff_secs), &stop_flag);
        backoff_secs = (backoff_secs * 2).min(15);
    }
}

enum StreamOutcome {
    HttpStatus(u32),
    ConnectedThenDropped,
    Failed,
}

#[allow(clippy::too_many_arguments)]
fn stream_once(
    secure: bool,
    host_w: &[u16],
    port: u16,
    path_w: &[u16],
    headers_w: &[u16],
    stop_flag: &AtomicBool,
    active_req: &HandleSlot,
    on_envelope: &EnvelopeCallback,
    on_status: &StatusCallback,
) -> StreamOutcome {
    unsafe {
        let session = WinHttpOpen(
            w!("PCRelayWindows/0.1"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return StreamOutcome::Failed;
        }
        let _session_guard = WinHttpGuard(session);

        let connect = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), port, 0);
        if connect.is_null() {
            return StreamOutcome::Failed;
        }
        let _connect_guard = WinHttpGuard(connect);

        let flags = if secure { WINHTTP_FLAG_SECURE } else { Default::default() };
        let request = WinHttpOpenRequest(
            connect,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if request.is_null() {
            return StreamOutcome::Failed;
        }

        // 65s read timeout comfortably covers the 25s server heartbeat while detecting dead NATs.
        let recv_timeout_ms: u32 = 65_000;
        let _ = WinHttpSetOption(
            Some(request),
            WINHTTP_OPTION_RECEIVE_TIMEOUT,
            Some(&recv_timeout_ms.to_ne_bytes()),
        );

        let _ = WinHttpAddRequestHeaders(
            request,
            &headers_w[..headers_w.len() - 1],
            WINHTTP_ADDREQ_FLAG_ADD,
        );

        active_req.set(request);
        let send_ok = WinHttpSendRequest(request, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(request, std::ptr::null_mut()).is_ok();

        if !send_ok {
            active_req.close_active();
            return StreamOutcome::Failed;
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let got_status = WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .is_ok();

        if !got_status || status_code != 200 {
            active_req.close_active();
            return if got_status {
                StreamOutcome::HttpStatus(status_code)
            } else {
                StreamOutcome::Failed
            };
        }

        on_status("已连接".to_string());

        let mut line_buf: Vec<u8> = Vec::with_capacity(4096);
        let mut chunk = [0u8; 4096];

        while !stop_flag.load(Ordering::SeqCst) {
            let mut bytes_read: u32 = 0;
            let ok = WinHttpReadData(
                request,
                chunk.as_mut_ptr() as *mut c_void,
                chunk.len() as u32,
                &mut bytes_read,
            )
            .is_ok();
            if !ok || bytes_read == 0 {
                break;
            }

            line_buf.extend_from_slice(&chunk[..bytes_read as usize]);
            while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
                let raw_line: Vec<u8> = line_buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&raw_line);
                let trimmed = line.trim();
                if let Some(json_part) = trimmed.strip_prefix("data:") {
                    let json_str = json_part.trim();
                    if let Ok(dto) = serde_json::from_str::<RelayEventDto>(json_str)
                        && let Ok(envelope) = STANDARD.decode(dto.envelope.trim())
                    {
                        on_envelope(envelope);
                    }
                }
            }
            // Prevent unbounded growth if a misconfigured proxy sends non-SSE binary data.
            if line_buf.len() > 64 * 1024 {
                break;
            }
        }

        active_req.close_active();
        StreamOutcome::ConnectedThenDropped
    }
}

fn sleep_interruptible(total: Duration, stop_flag: &AtomicBool) {
    let step = Duration::from_millis(200);
    let mut elapsed = Duration::ZERO;
    while elapsed < total && !stop_flag.load(Ordering::SeqCst) {
        std::thread::sleep(step);
        elapsed += step;
    }
}
