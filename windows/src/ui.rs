use qrcode::{Color, EcLevel, QrCode};
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreateSolidBrush, DeleteObject, EndPaint, FillRect, HBRUSH,
    HFONT, InvalidateRect, PAINTSTRUCT, UpdateWindow,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
    WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSRegisterSessionNotification,
    WTSSessionInfoEx, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NONE, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL, FindWindowW,
    GWLP_USERDATA, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowTextW,
    HICON, HMENU, IDI_INFORMATION, IDYES, IMAGE_ICON, IsDialogMessageW, LR_DEFAULTSIZE, LR_SHARED, LoadIconW,
    LoadImageW, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MF_CHECKED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, MessageBoxW, NONCLIENTMETRICSW, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SM_CXSCREEN, SM_CYSCREEN, SPI_GETNONCLIENTMETRICS, SW_SHOW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, SystemParametersInfoW, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_DESTROY, WM_LBUTTONUP, WM_PAINT, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETFONT,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_DLGMODALFRAME,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WTS_CONSOLE_CONNECT,
    WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK,
    WTS_SESSION_UNLOCK,
};
use windows::core::{PCWSTR, PWSTR, w};

use crate::ble::BlePeripheralService;
use crate::config::AppConfig;
use crate::crypto::{NotificationDeduplicator, decrypt_envelope};
use crate::relay::RelayClient;

const TRAY_WINDOW_CLASS: PCWSTR = w!("PCRelayTrayHiddenWindow");

const WM_TRAY_ICON: u32 = WM_APP + 1;
const WM_UI_EVENT: u32 = WM_APP + 2;
const WM_ALREADY_RUNNING: u32 = WM_APP + 3;

const CMD_TOGGLE_BLE: usize = 1001;
const CMD_TOGGLE_RELAY: usize = 1002;
const CMD_SHOW_QR: usize = 1003;
const CMD_COPY_URI: usize = 1004;
const CMD_IMPORT_URI: usize = 1005;
const CMD_CONFIG_RELAY: usize = 1006;
const CMD_REGEN_KEY: usize = 1007;
const CMD_SEND_TEST: usize = 1008;
const CMD_QUIT: usize = 1009;
const CMD_TOGGLE_PAUSE_LOCKED: usize = 1010;

const ID_BTN_OK: usize = 1; // IDOK: triggered by Enter via IsDialogMessageW
const ID_BTN_CANCEL: usize = 2; // IDCANCEL: triggered by Esc via IsDialogMessageW
const ID_BTN_COPY: usize = 2003;

enum UiEvent {
    BleStatus(String),
    RelayStatus(String),
    Toast {
        app: String,
        title: String,
        body: String,
        source: String,
    },
}

struct AppState {
    hwnd: HWND,
    hinstance: HINSTANCE,
    tray_icon: HICON,
    taskbar_created_msg: u32,
    config: AppConfig,
    screen_locked: bool,
    ble_status: String,
    relay_status: String,
    ble: BlePeripheralService,
    relay: RelayClient,
    events: Arc<Mutex<Vec<UiEvent>>>,
}

thread_local! {
    static APP_STATE: RefCell<Option<Box<AppState>>> = const { RefCell::new(None) };
    static MODAL_OPEN: Cell<bool> = const { Cell::new(false) };
}

struct ModalGuard;

impl ModalGuard {
    fn try_enter() -> Option<Self> {
        MODAL_OPEN.with(|flag| {
            if flag.get() {
                None
            } else {
                flag.set(true);
                Some(Self)
            }
        })
    }
}

impl Drop for ModalGuard {
    fn drop(&mut self) {
        MODAL_OPEN.with(|flag| flag.set(false));
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide_trunc(dst: &mut [u16], text: &str) {
    dst.fill(0);
    let max_chars = dst.len().saturating_sub(1);
    for (i, unit) in text.encode_utf16().take(max_chars).enumerate() {
        dst[i] = unit;
    }
}

fn post_ui_event(hwnd_raw: usize, queue: &Mutex<Vec<UiEvent>>, event: UiEvent) {
    {
        let mut g = queue.lock().unwrap_or_else(|e| e.into_inner());
        g.push(event);
    }
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), WM_UI_EVENT, WPARAM(0), LPARAM(0));
    }
}

pub fn notify_existing_instance() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(TRAY_WINDOW_CLASS, PCWSTR::null())
            && !hwnd.0.is_null()
        {
            let _ = PostMessageW(Some(hwnd), WM_ALREADY_RUNNING, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn run_tray_app() {
    unsafe {
        let hmodule = GetModuleHandleW(None).unwrap_or_default();
        let hinstance = HINSTANCE(hmodule.0);

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance,
            lpszClassName: TRAY_WINDOW_CLASS,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            TRAY_WINDOW_CLASS,
            w!("PC Relay"),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance),
            None,
        )
        .expect("failed to create hidden tray window");

        let tray_icon = load_tray_icon(hinstance);
        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));

        let config = AppConfig::load_or_create();
        let dedup = Arc::new(NotificationDeduplicator::new(256));
        let events = Arc::new(Mutex::new(Vec::<UiEvent>::new()));
        let hwnd_raw = hwnd.0 as usize;

        let shared_key = Arc::new(Mutex::new(config.e2ee_key_bytes()));

        let ble_on_env = {
            let dedup = Arc::clone(&dedup);
            let events = Arc::clone(&events);
            let shared_key = Arc::clone(&shared_key);
            Arc::new(move |env: Vec<u8>| {
                handle_envelope(&env, "BLE", &shared_key, &dedup, hwnd_raw, &events);
            })
        };
        let ble_on_status = {
            let events = Arc::clone(&events);
            Arc::new(move |s: String| {
                post_ui_event(hwnd_raw, &events, UiEvent::BleStatus(s));
            })
        };

        let relay_on_env = {
            let dedup = Arc::clone(&dedup);
            let events = Arc::clone(&events);
            let shared_key = Arc::clone(&shared_key);
            Arc::new(move |env: Vec<u8>| {
                handle_envelope(&env, "Relay", &shared_key, &dedup, hwnd_raw, &events);
            })
        };
        let relay_on_status = {
            let events = Arc::clone(&events);
            Arc::new(move |s: String| {
                post_ui_event(hwnd_raw, &events, UiEvent::RelayStatus(s));
            })
        };

        let state = Box::new(AppState {
            hwnd,
            hinstance,
            tray_icon,
            taskbar_created_msg,
            config,
            screen_locked: query_session_locked(),
            ble_status: "初始化中...".to_string(),
            relay_status: "初始化中...".to_string(),
            ble: BlePeripheralService::new(ble_on_env, ble_on_status),
            relay: RelayClient::new(relay_on_env, relay_on_status),
            events,
        });

        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        add_tray_icon(state.hwnd, state.tray_icon);

        SHARED_KEY.with(|cell| *cell.borrow_mut() = Some(shared_key));
        sync_ble(&state);
        sync_relay(&state);
        APP_STATE.with(|cell| *cell.borrow_mut() = Some(state));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        APP_STATE.with(|cell| {
            if let Some(state) = cell.borrow_mut().take() {
                let _ = WTSUnRegisterSessionNotification(state.hwnd);
                state.ble.stop();
                state.relay.stop();
                remove_tray_icon(state.hwnd);
            }
        });
    }
}

thread_local! {
    static SHARED_KEY: RefCell<Option<Arc<Mutex<Option<[u8; 32]>>>>> = const { RefCell::new(None) };
}

fn sync_shared_key(key: Option<[u8; 32]>) {
    SHARED_KEY.with(|cell| {
        if let Some(sk) = cell.borrow().as_ref() {
            *sk.lock().unwrap_or_else(|e| e.into_inner()) = key;
        }
    });
}

fn handle_envelope(
    envelope: &[u8],
    source: &str,
    shared_key: &Mutex<Option<[u8; 32]>>,
    dedup: &NotificationDeduplicator,
    hwnd_raw: usize,
    events: &Mutex<Vec<UiEvent>>,
) {
    let key = *shared_key.lock().unwrap_or_else(|e| e.into_inner());
    let Some(key) = key else { return };
    let Some(payload) = decrypt_envelope(envelope, &key) else {
        return;
    };
    if !dedup.should_accept(&payload.id) {
        return;
    }
    post_ui_event(
        hwnd_raw,
        events,
        UiEvent::Toast {
            app: payload.app,
            title: payload.title,
            body: payload.text,
            source: source.to_string(),
        },
    );
}

fn sync_ble(state: &AppState) {
    if state.config.ble_enabled {
        state.ble.start(state.config.device_name.clone());
    } else {
        state.ble.stop();
    }
}

fn sync_relay(state: &AppState) {
    if state.config.relay_enabled {
        state.relay.start(state.config.clone());
    } else {
        state.relay.stop();
    }
}

unsafe fn load_tray_icon(hinstance: HINSTANCE) -> HICON {
    // Resource ID 2 = Assets/TrayIcon.ico embedded by build.rs; fall back to ID 1 then system info icon.
    for res_id in [2u16, 1u16] {
        if let Ok(handle) = unsafe {
            LoadImageW(
                Some(hinstance),
                PCWSTR(res_id as usize as *const u16),
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            )
        } && !handle.is_invalid()
        {
            return HICON(handle.0);
        }
    }
    unsafe { LoadIconW(None, IDI_INFORMATION).unwrap_or_default() }
}

unsafe fn add_tray_icon(hwnd: HWND, icon: HICON) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    copy_wide_trunc(&mut nid.szTip, "PC Relay");
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn show_toast(hwnd: HWND, icon: HICON, app_name: &str, title: &str, body: &str, source: &str) {
    let trimmed_app = app_name.trim();
    let trimmed_title = title.trim();
    let header = if trimmed_app.is_empty() {
        trimmed_title.to_string()
    } else if trimmed_title.is_empty() || trimmed_app.eq_ignore_ascii_case(trimmed_title) {
        trimmed_app.to_string()
    } else {
        format!("{trimmed_app} · {trimmed_title}")
    };

    let tip_title = format!("{header} [{source}]");
    let tip_body = if body.trim().is_empty() {
        "(空通知)"
    } else {
        body.trim()
    };

    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO | NIF_ICON,
        hIcon: icon,
        dwInfoFlags: NIIF_NONE,
        ..Default::default()
    };
    copy_wide_trunc(&mut nid.szInfoTitle, &tip_title);
    copy_wide_trunc(&mut nid.szInfo, tip_body);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TRAY_ICON {
        let event = (lparam.0 & 0xFFFF) as u32;
        if (event == WM_RBUTTONUP || event == WM_LBUTTONUP) && !MODAL_OPEN.with(Cell::get) {
            show_context_menu(hwnd);
        }
        return LRESULT(0);
    }

    if msg == WM_UI_EVENT {
        drain_ui_events();
        return LRESULT(0);
    }

    if msg == WM_ALREADY_RUNNING {
        APP_STATE.with(|cell| {
            if let Some(state) = cell.borrow().as_ref() {
                show_toast(
                    state.hwnd,
                    state.tray_icon,
                    "PC Relay",
                    "已在后台运行",
                    "请点击右下角系统托盘图标操作",
                    "提示",
                );
            }
        });
        return LRESULT(0);
    }

    if msg == WM_COMMAND {
        let cmd = wparam.0 & 0xFFFF;
        handle_menu_command(cmd);
        return LRESULT(0);
    }

    if msg == WM_POWERBROADCAST {
        let pbt = wparam.0 as u32;
        if pbt == PBT_APMRESUMEAUTOMATIC || pbt == PBT_APMRESUMESUSPEND {
            APP_STATE.with(|cell| {
                if let Some(state) = cell.borrow().as_ref() {
                    state.ble.restart_if_running(state.config.device_name.clone());
                    state.relay.reconnect_if_running();
                }
            });
        }
        return LRESULT(1);
    }

    if msg == WM_WTSSESSION_CHANGE {
        let event = wparam.0 as u32;
        let next_locked = match event {
            WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => Some(true),
            WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => Some(false),
            _ => None,
        };
        if let Some(locked) = next_locked {
            APP_STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().as_mut() {
                    state.screen_locked = locked;
                }
            });
        }
        return LRESULT(0);
    }

    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }

    let mut is_taskbar_created = false;
    APP_STATE.with(|cell| {
        if let Some(state) = cell.borrow().as_ref()
            && state.taskbar_created_msg != 0
            && msg == state.taskbar_created_msg
        {
            unsafe { add_tray_icon(state.hwnd, state.tray_icon) };
            is_taskbar_created = true;
        }
    });
    if is_taskbar_created {
        return LRESULT(0);
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn drain_ui_events() {
    let pending: Vec<UiEvent> = APP_STATE.with(|cell| {
        let borrow = cell.borrow();
        let Some(state) = borrow.as_ref() else {
            return Vec::new();
        };
        let mut g = state.events.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *g)
    });

    APP_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else { return };
        for ev in pending {
            match ev {
                UiEvent::BleStatus(s) => state.ble_status = s,
                UiEvent::RelayStatus(s) => state.relay_status = s,
                UiEvent::Toast {
                    app,
                    title,
                    body,
                    source,
                } => {
                    if state.config.pause_when_locked && state.screen_locked {
                        continue;
                    }
                    show_toast(state.hwnd, state.tray_icon, &app, &title, &body, &source);
                }
            }
        }
    });
}

fn query_session_locked() -> bool {
    unsafe {
        let mut buffer = PWSTR::null();
        let mut bytes_returned = 0u32;
        let ok = WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes_returned,
        )
        .is_ok();
        if !ok || buffer.is_null() {
            return false;
        }
        let locked = if (bytes_returned as usize) >= std::mem::size_of::<WTSINFOEXW>() {
            let info = &*(buffer.0 as *const WTSINFOEXW);
            info.Level == 1
                && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK
        } else {
            false
        };
        WTSFreeMemory(buffer.0 as *mut _);
        locked
    }
}

fn show_context_menu(hwnd: HWND) {
    let snapshot = APP_STATE.with(|cell| {
        cell.borrow().as_ref().map(|s| {
            (
                s.ble_status.clone(),
                s.relay_status.clone(),
                s.config.ble_enabled,
                s.config.relay_enabled,
                s.config.pause_when_locked,
            )
        })
    });
    let Some((ble_status, relay_status, ble_enabled, relay_enabled, pause_when_locked)) = snapshot
    else {
        return;
    };

    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let ble_label = to_wide(&format!("BLE: {ble_status}"));
        let relay_label = to_wide(&format!("Relay: {relay_status}"));

        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(ble_label.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(relay_label.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        let ble_flag = MF_STRING | if ble_enabled { MF_CHECKED } else { MF_UNCHECKED };
        let relay_flag = MF_STRING | if relay_enabled { MF_CHECKED } else { MF_UNCHECKED };
        let pause_flag = MF_STRING | if pause_when_locked { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, ble_flag, CMD_TOGGLE_BLE, w!("启用蓝牙接收 (BLE)"));
        let _ = AppendMenuW(menu, relay_flag, CMD_TOGGLE_RELAY, w!("启用中转接收 (Relay)"));
        let _ = AppendMenuW(
            menu,
            pause_flag,
            CMD_TOGGLE_PAUSE_LOCKED,
            w!("锁屏时暂停转发"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        let _ = AppendMenuW(menu, MF_STRING, CMD_SHOW_QR, w!("显示配对二维码..."));
        let _ = AppendMenuW(menu, MF_STRING, CMD_COPY_URI, w!("复制配对码 (pcrelay://...)"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_IMPORT_URI, w!("导入配对码..."));
        let _ = AppendMenuW(menu, MF_STRING, CMD_CONFIG_RELAY, w!("配置 Relay 地址与令牌..."));
        let _ = AppendMenuW(menu, MF_STRING, CMD_REGEN_KEY, w!("重新生成配对密钥..."));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        let _ = AppendMenuW(menu, MF_STRING, CMD_SEND_TEST, w!("发送测试通知"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("退出 PC Relay"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, Some(0), hwnd, None);
        let _ = DestroyMenu(menu);
    }
}

fn handle_menu_command(cmd: usize) {
    match cmd {
        CMD_TOGGLE_BLE => APP_STATE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.config.ble_enabled = !state.config.ble_enabled;
                state.config.save();
                sync_ble(state);
            }
        }),
        CMD_TOGGLE_RELAY => APP_STATE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.config.relay_enabled = !state.config.relay_enabled;
                state.config.save();
                sync_relay(state);
            }
        }),
        CMD_TOGGLE_PAUSE_LOCKED => APP_STATE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.config.pause_when_locked = !state.config.pause_when_locked;
                state.config.save();
            }
        }),
        CMD_SHOW_QR => {
            let Some(_modal) = ModalGuard::try_enter() else { return };
            let info = APP_STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|s| (s.hwnd, s.hinstance, s.tray_icon, s.config.build_pairing_uri()))
            });
            if let Some((hwnd, hinst, icon, uri)) = info {
                show_qr_dialog(hwnd, hinst, icon, &uri);
            }
        }
        CMD_COPY_URI => APP_STATE.with(|cell| {
            if let Some(state) = cell.borrow().as_ref() {
                let uri = state.config.build_pairing_uri();
                copy_to_clipboard(&uri);
                show_toast(
                    state.hwnd,
                    state.tray_icon,
                    "PC Relay",
                    "配对码已复制",
                    "可直接粘贴到 Android 或其他电脑导入",
                    "本地",
                );
            }
        }),
        CMD_IMPORT_URI => {
            let Some(_modal) = ModalGuard::try_enter() else { return };
            let info = APP_STATE.with(|cell| {
                cell.borrow().as_ref().map(|s| (s.hwnd, s.hinstance))
            });
            if let Some((hwnd, hinst)) = info
                && let Some(input) = prompt_single_input(
                    hwnd,
                    hinst,
                    "导入配对码",
                    "粘贴 pcrelay://v1?... 配对串：",
                    "",
                )
            {
                let mut ok = false;
                APP_STATE.with(|cell| {
                    if let Some(state) = cell.borrow_mut().as_mut()
                        && state.config.apply_pairing_uri(&input)
                    {
                        state.config.save();
                        sync_shared_key(state.config.e2ee_key_bytes());
                        sync_relay(state);
                        ok = true;
                    }
                });
                if !ok {
                    unsafe {
                        MessageBoxW(
                            Some(hwnd),
                            w!("配对码格式无效，请检查是否以 pcrelay://v1? 开头且包含有效的 32 字节 key。"),
                            w!("PC Relay"),
                            MB_OK | MB_ICONWARNING,
                        );
                    }
                }
            }
        }
        CMD_CONFIG_RELAY => {
            let Some(_modal) = ModalGuard::try_enter() else { return };
            let info = APP_STATE.with(|cell| {
                cell.borrow().as_ref().map(|s| {
                    (
                        s.hwnd,
                        s.hinstance,
                        s.config.relay_url.clone(),
                        s.config.relay_token.clone(),
                    )
                })
            });
            if let Some((hwnd, hinst, old_url, old_token)) = info
                && let Some((new_url, new_token)) =
                    prompt_relay_config(hwnd, hinst, &old_url, &old_token)
            {
                APP_STATE.with(|cell| {
                    if let Some(state) = cell.borrow_mut().as_mut() {
                        state.config.relay_url = new_url;
                        state.config.relay_token = new_token;
                        state.config.save();
                        sync_relay(state);
                    }
                });
            }
        }
        CMD_REGEN_KEY => {
            let Some(_modal) = ModalGuard::try_enter() else { return };
            let hwnd = APP_STATE.with(|cell| cell.borrow().as_ref().map(|s| s.hwnd));
            if let Some(hwnd) = hwnd {
                let res = unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        w!("重新生成后，手机端和其他电脑需要重新导入新配对码才能解密通知，确定继续？"),
                        w!("重新生成配对密钥"),
                        MB_YESNO | MB_ICONQUESTION,
                    )
                };
                if res == IDYES {
                    APP_STATE.with(|cell| {
                        if let Some(state) = cell.borrow_mut().as_mut() {
                            state.config.regenerate_credentials();
                            state.config.save();
                            sync_shared_key(state.config.e2ee_key_bytes());
                            sync_relay(state);
                        }
                    });
                }
            }
        }
        CMD_SEND_TEST => APP_STATE.with(|cell| {
            if let Some(state) = cell.borrow().as_ref() {
                show_toast(
                    state.hwnd,
                    state.tray_icon,
                    "PC Relay",
                    "通知通道正常",
                    "这是一条本地测试通知",
                    "测试",
                );
            }
        }),
        CMD_QUIT => APP_STATE.with(|cell| {
            if let Some(state) = cell.borrow().as_ref() {
                unsafe {
                    let _ = DestroyWindow(state.hwnd);
                }
            }
        }),
        _ => {}
    }
}

fn copy_to_clipboard(text: &str) {
    let wide = to_wide(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
                // CF_UNICODETEXT = 13
                let _ = SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(hmem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

fn create_ui_font() -> HFONT {
    unsafe {
        let mut ncm = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        if SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut _),
            Default::default(),
        )
        .is_ok()
        {
            return CreateFontIndirectW(&ncm.lfMessageFont);
        }
        HFONT::default()
    }
}

fn set_font(hwnd: HWND, font: HFONT) {
    if !font.is_invalid() {
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
    }
}

fn get_edit_text(hwnd: HWND) -> String {
    let mut buf = vec![0u16; 2048];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}

fn center_pos(width: i32, height: i32) -> (i32, i32) {
    unsafe {
        let sx = GetSystemMetrics(SM_CXSCREEN);
        let sy = GetSystemMetrics(SM_CYSCREEN);
        ((sx - width).max(0) / 2, (sy - height).max(0) / 2)
    }
}

// ============================================================================
// Modal Dialog 1: Pairing QR Code (GDI vector rendering via `qrcode`)
// ============================================================================

struct QrDialogData {
    modules: Vec<Color>,
    side: usize,
    uri: String,
    parent_hwnd: HWND,
    tray_icon: HICON,
    done: bool,
}

fn show_qr_dialog(parent: HWND, hinst: HINSTANCE, tray_icon: HICON, uri: &str) {
    let Ok(code) = QrCode::with_error_correction_level(uri.as_bytes(), EcLevel::M) else {
        copy_to_clipboard(uri);
        return;
    };

    let side = code.width();
    let modules = code.into_colors();
    let data = Box::new(QrDialogData {
        modules,
        side,
        uri: uri.to_string(),
        parent_hwnd: parent,
        tray_icon,
        done: false,
    });
    let data_ptr = Box::into_raw(data);

    unsafe {
        let class_name = w!("PCRelayQrDialogClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(qr_dlg_proc),
            hInstance: hinst,
            lpszClassName: class_name,
            hbrBackground: HBRUSH(16 as *mut _), // COLOR_BTNFACE + 1
            ..Default::default()
        };
        RegisterClassW(&wc);

        let w = 360;
        let h = 420;
        let (x, y) = center_pos(w, h);
        let Ok(dlg) = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class_name,
            w!("配对二维码 - PC Relay"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            w,
            h,
            Some(parent),
            None,
            Some(hinst),
            None,
        ) else {
            let _ = Box::from_raw(data_ptr);
            return;
        };

        SetWindowLongPtrW(dlg, GWLP_USERDATA, data_ptr as isize);
        let font = create_ui_font();

        if let Ok(lbl) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("在 Android 端点击「扫码导入配对码」扫描下方二维码，即可导入密钥与 Relay 配置。"),
            WS_CHILD | WS_VISIBLE,
            20,
            14,
            306,
            38,
            Some(dlg),
            None,
            Some(hinst),
            None,
        ) {
            set_font(lbl, font);
        }

        if let Ok(copy_btn) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("复制配对码"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            110,
            336,
            104,
            30,
            Some(dlg),
            Some(HMENU(ID_BTN_COPY as *mut _)),
            Some(hinst),
            None,
        ) {
            set_font(copy_btn, font);
        }

        if let Ok(close_btn) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("关闭"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
            226,
            336,
            96,
            30,
            Some(dlg),
            Some(HMENU(ID_BTN_OK as *mut _)),
            Some(hinst),
            None,
        ) {
            set_font(close_btn, font);
        }

        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = UpdateWindow(dlg);
        let _ = InvalidateRect(Some(dlg), None, true);

        let mut quit_code: Option<i32> = None;
        let mut msg = MSG::default();
        while !(*data_ptr).done {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                quit_code = Some(msg.wParam.0 as i32);
                break;
            }
            if !IsDialogMessageW(dlg, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !(*data_ptr).done {
            // Destroy dialog before freeing `data_ptr` so `GWLP_USERDATA` never dangles.
            let _ = DestroyWindow(dlg);
        }
        if let Some(code) = quit_code {
            PostQuitMessage(code);
        }

        if !font.is_invalid() {
            let _ = DeleteObject(font.into());
        }
        let _ = Box::from_raw(data_ptr);
    }
}

unsafe extern "system" fn qr_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut QrDialogData };
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !ptr.is_null() {
                let data = unsafe { &*ptr };
                let box_left = 48;
                let box_top = 60;
                let box_size = 256;

                let white_brush = unsafe { CreateSolidBrush(COLORREF(0x00FF_FFFF)) };
                let black_brush = unsafe { CreateSolidBrush(COLORREF(0x0000_0000)) };

                let bg_rect = RECT {
                    left: box_left,
                    top: box_top,
                    right: box_left + box_size,
                    bottom: box_top + box_size,
                };
                unsafe { FillRect(hdc, &bg_rect, white_brush) };

                let quiet_modules = data.side + 8; // 4-module quiet zone on every side
                let cell = (box_size / quiet_modules as i32).max(1);
                let drawn_size = cell * data.side as i32;
                let origin_x = box_left + (box_size - drawn_size) / 2;
                let origin_y = box_top + (box_size - drawn_size) / 2;

                for r in 0..data.side {
                    for c in 0..data.side {
                        if data.modules[r * data.side + c] == Color::Dark {
                            let rect = RECT {
                                left: origin_x + c as i32 * cell,
                                top: origin_y + r as i32 * cell,
                                right: origin_x + (c as i32 + 1) * cell,
                                bottom: origin_y + (r as i32 + 1) * cell,
                            };
                            unsafe { FillRect(hdc, &rect, black_brush) };
                        }
                    }
                }

                unsafe {
                    let _ = DeleteObject(white_brush.into());
                    let _ = DeleteObject(black_brush.into());
                }
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            if id == ID_BTN_COPY && !ptr.is_null() {
                let data = unsafe { &*ptr };
                copy_to_clipboard(&data.uri);
                show_toast(
                    data.parent_hwnd,
                    data.tray_icon,
                    "PC Relay",
                    "配对码已复制",
                    "可直接粘贴到 Android 或其他电脑导入",
                    "本地",
                );
                return LRESULT(0);
            }
            if id == ID_BTN_OK || id == ID_BTN_CANCEL {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                unsafe {
                    (*ptr).done = true;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ============================================================================
// Modal Dialog 2 & 3: Single Input & Relay Two-Field Form
// ============================================================================

struct FormDialogData {
    edit1: HWND,
    edit2: Option<HWND>,
    accepted: bool,
    val1: String,
    val2: String,
    done: bool,
}

fn prompt_single_input(
    parent: HWND,
    hinst: HINSTANCE,
    title: &str,
    label: &str,
    initial: &str,
) -> Option<String> {
    run_form_dialog(parent, hinst, title, label, initial, None).map(|(v1, _)| v1)
}

fn prompt_relay_config(
    parent: HWND,
    hinst: HINSTANCE,
    url: &str,
    token: &str,
) -> Option<(String, String)> {
    run_form_dialog(
        parent,
        hinst,
        "配置 Relay 服务",
        "Relay 地址（如 https://relay.example.com，留空仅用蓝牙）：",
        url,
        Some(("Bearer Token（可选）：", token)),
    )
}

fn run_form_dialog(
    parent: HWND,
    hinst: HINSTANCE,
    title: &str,
    label1: &str,
    init1: &str,
    second: Option<(&str, &str)>,
) -> Option<(String, String)> {
    let data = Box::new(FormDialogData {
        edit1: HWND::default(),
        edit2: None,
        accepted: false,
        val1: String::new(),
        val2: String::new(),
        done: false,
    });
    let data_ptr = Box::into_raw(data);

    unsafe {
        let class_name = w!("PCRelayFormDialogClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(form_dlg_proc),
            hInstance: hinst,
            lpszClassName: class_name,
            hbrBackground: HBRUSH(16 as *mut _),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let w = 440;
        let h = if second.is_some() { 205 } else { 150 };
        let (x, y) = center_pos(w, h);
        let title_w = to_wide(title);

        let Ok(dlg) = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class_name,
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            w,
            h,
            Some(parent),
            None,
            Some(hinst),
            None,
        ) else {
            let _ = Box::from_raw(data_ptr);
            return None;
        };

        SetWindowLongPtrW(dlg, GWLP_USERDATA, data_ptr as isize);
        let font = create_ui_font();

        let l1_w = to_wide(label1);
        if let Ok(lbl1) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR(l1_w.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            16,
            14,
            396,
            20,
            Some(dlg),
            None,
            Some(hinst),
            None,
        ) {
            set_font(lbl1, font);
        }

        let i1_w = to_wide(init1);
        if let Ok(edit1) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            PCWSTR(i1_w.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            16,
            38,
            396,
            24,
            Some(dlg),
            None,
            Some(hinst),
            None,
        ) {
            set_font(edit1, font);
            (*data_ptr).edit1 = edit1;
        }

        let btn_top = if let Some((label2, init2)) = second {
            let l2_w = to_wide(label2);
            if let Ok(lbl2) = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                PCWSTR(l2_w.as_ptr()),
                WS_CHILD | WS_VISIBLE,
                16,
                72,
                396,
                20,
                Some(dlg),
                None,
                Some(hinst),
                None,
            ) {
                set_font(lbl2, font);
            }

            let i2_w = to_wide(init2);
            if let Ok(edit2) = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                PCWSTR(i2_w.as_ptr()),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                16,
                96,
                396,
                24,
                Some(dlg),
                None,
                Some(hinst),
                None,
            ) {
                set_font(edit2, font);
                (*data_ptr).edit2 = Some(edit2);
            }
            132
        } else {
            76
        };

        if let Ok(ok_btn) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("保存"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
            244,
            btn_top,
            80,
            28,
            Some(dlg),
            Some(HMENU(ID_BTN_OK as *mut _)),
            Some(hinst),
            None,
        ) {
            set_font(ok_btn, font);
        }

        if let Ok(cancel_btn) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("取消"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            332,
            btn_top,
            80,
            28,
            Some(dlg),
            Some(HMENU(ID_BTN_CANCEL as *mut _)),
            Some(hinst),
            None,
        ) {
            set_font(cancel_btn, font);
        }

        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = UpdateWindow(dlg);

        let mut quit_code: Option<i32> = None;
        let mut msg = MSG::default();
        while !(*data_ptr).done {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                quit_code = Some(msg.wParam.0 as i32);
                break;
            }
            if !IsDialogMessageW(dlg, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !(*data_ptr).done {
            let _ = DestroyWindow(dlg);
        }
        if let Some(code) = quit_code {
            PostQuitMessage(code);
        }

        if !font.is_invalid() {
            let _ = DeleteObject(font.into());
        }

        let result_box = Box::from_raw(data_ptr);
        if result_box.accepted {
            Some((result_box.val1, result_box.val2))
        } else {
            None
        }
    }
}

unsafe extern "system" fn form_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FormDialogData };
    match msg {
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            if id == ID_BTN_OK && !ptr.is_null() {
                let data = unsafe { &mut *ptr };
                data.val1 = get_edit_text(data.edit1);
                if let Some(e2) = data.edit2 {
                    data.val2 = get_edit_text(e2);
                }
                data.accepted = true;
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            if id == ID_BTN_CANCEL {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                unsafe {
                    (*ptr).done = true;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
