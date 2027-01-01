use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use windows::Devices::Bluetooth::{BluetoothAdapter, BluetoothError};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristicProperties, GattLocalCharacteristic, GattLocalCharacteristicParameters,
    GattProtectionLevel, GattReadRequestedEventArgs, GattServiceProvider,
    GattServiceProviderAdvertisementStatus, GattServiceProviderAdvertisementStatusChangedEventArgs,
    GattServiceProviderAdvertisingParameters, GattSession, GattSessionStatus,
    GattSessionStatusChangedEventArgs, GattWriteOption, GattWriteRequestedEventArgs,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::ble_assembler::BleChunkAssembler;
use crate::config::{BLE_SERVICE_UUID, BLE_STATUS_CHAR_UUID, BLE_WRITE_CHAR_UUID};

pub type EnvelopeCallback = Arc<dyn Fn(Vec<u8>) + Send + Sync>;
pub type StatusCallback = Arc<dyn Fn(String) + Send + Sync>;

struct TrackedSession {
    seq: u64,
    session: GattSession,
    status_token: Option<i64>,
}

struct BleInner {
    provider: Option<GattServiceProvider>,
    write_char: Option<GattLocalCharacteristic>,
    status_char: Option<GattLocalCharacteristic>,
    write_token: Option<i64>,
    read_token: Option<i64>,
    sub_token: Option<i64>,
    adv_token: Option<i64>,
    active_sessions: HashMap<String, TrackedSession>,
    next_session_seq: u64,
    generation: u64,
    running: bool,
    device_name: String,
}

pub struct BlePeripheralService {
    inner: Arc<Mutex<BleInner>>,
    assembler: Arc<BleChunkAssembler>,
    on_envelope: EnvelopeCallback,
    on_status: StatusCallback,
}

impl BlePeripheralService {
    pub fn new(on_envelope: EnvelopeCallback, on_status: StatusCallback) -> Self {
        Self {
            inner: Arc::new(Mutex::new(BleInner {
                provider: None,
                write_char: None,
                status_char: None,
                write_token: None,
                read_token: None,
                sub_token: None,
                adv_token: None,
                active_sessions: HashMap::new(),
                next_session_seq: 0,
                generation: 0,
                running: false,
                device_name: String::new(),
            })),
            assembler: Arc::new(BleChunkAssembler::new()),
            on_envelope,
            on_status,
        }
    }

    pub fn start(&self, device_name: String) {
        self.stop();
        let generation = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.generation = guard.generation.wrapping_add(1);
            guard.device_name = device_name.clone();
            guard.generation
        };

        let inner = Arc::clone(&self.inner);
        let assembler = Arc::clone(&self.assembler);
        let on_envelope = Arc::clone(&self.on_envelope);
        let on_status = Arc::clone(&self.on_status);

        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Err(msg) =
                start_on_mta(&inner, generation, assembler, device_name, on_envelope, &on_status)
            {
                let still_current = inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .generation
                    == generation;
                if still_current {
                    on_status(msg);
                }
            }
            unsafe {
                CoUninitialize();
            }
        });
    }

    pub fn stop(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.generation = guard.generation.wrapping_add(1);
        let write_tok = guard.write_token.take();
        let read_tok = guard.read_token.take();
        let sub_tok = guard.sub_token.take();
        let adv_tok = guard.adv_token.take();
        let write_char = guard.write_char.take();
        let status_char = guard.status_char.take();
        let provider = guard.provider.take();
        let active_sessions = std::mem::take(&mut guard.active_sessions);
        guard.running = false;
        drop(guard);

        for (_, tracked) in active_sessions {
            if let Some(tok) = tracked.status_token {
                let _ = tracked.session.RemoveSessionStatusChanged(tok);
            }
        }
        if let (Some(ch), Some(tok)) = (write_char, write_tok) {
            let _ = ch.RemoveWriteRequested(tok);
        }
        if let Some(ch) = status_char {
            if let Some(tok) = read_tok {
                let _ = ch.RemoveReadRequested(tok);
            }
            if let Some(tok) = sub_tok {
                let _ = ch.RemoveSubscribedClientsChanged(tok);
            }
        }
        if let Some(provider) = provider {
            if let Some(tok) = adv_tok {
                let _ = provider.RemoveAdvertisementStatusChanged(tok);
            }
            let _ = provider.StopAdvertising();
        }
        (self.on_status)("已关闭".to_string());
    }

    pub fn restart_if_running(&self, device_name: String) {
        let is_running = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .running;
        if is_running {
            self.start(device_name);
        }
    }
}

impl Drop for BlePeripheralService {
    fn drop(&mut self) {
        self.stop();
    }
}

fn start_on_mta(
    inner: &Arc<Mutex<BleInner>>,
    generation: u64,
    assembler: Arc<BleChunkAssembler>,
    device_name: String,
    on_envelope: EnvelopeCallback,
    on_status: &StatusCallback,
) -> Result<(), String> {
    let adapter = BluetoothAdapter::GetDefaultAsync()
        .map_err(|e| format!("查询蓝牙适配器失败: {e}"))?
        .get()
        .map_err(|_| "未检测到蓝牙适配器".to_string())?;

    if !adapter
        .IsPeripheralRoleSupported()
        .unwrap_or(false)
    {
        return Err("当前蓝牙硬件不支持 BLE 外设模式".to_string());
    }

    let provider_res = GattServiceProvider::CreateAsync(BLE_SERVICE_UUID)
        .map_err(|e| format!("创建 GATT 服务失败: {e}"))?
        .get()
        .map_err(|e| format!("创建 GATT 服务失败: {e}"))?;

    let err = provider_res
        .Error()
        .unwrap_or(BluetoothError::OtherError);
    if err != BluetoothError::Success {
        return Err(format!("创建 GATT 服务失败: {err:?}"));
    }
    let provider = provider_res
        .ServiceProvider()
        .map_err(|e| format!("获取 GATT Provider 失败: {e}"))?;
    let service = provider
        .Service()
        .map_err(|e| format!("获取 GATT Service 失败: {e}"))?;

    // Write characteristic (7C5A0002)
    let write_params = GattLocalCharacteristicParameters::new()
        .map_err(|e| format!("初始化写入特征参数失败: {e}"))?;
    write_params
        .SetCharacteristicProperties(
            GattCharacteristicProperties::Write | GattCharacteristicProperties::WriteWithoutResponse,
        )
        .map_err(|e| format!("设置写入属性失败: {e}"))?;
    write_params
        .SetWriteProtectionLevel(GattProtectionLevel::Plain)
        .map_err(|e| format!("设置保护级别失败: {e}"))?;

    let write_res = service
        .CreateCharacteristicAsync(BLE_WRITE_CHAR_UUID, &write_params)
        .map_err(|e| format!("创建写入特征失败: {e}"))?
        .get()
        .map_err(|e| format!("创建写入特征失败: {e}"))?;
    if write_res.Error().unwrap_or(BluetoothError::OtherError) != BluetoothError::Success {
        return Err("创建写入特征失败".to_string());
    }
    let write_char = write_res
        .Characteristic()
        .map_err(|e| format!("获取写入特征失败: {e}"))?;

    let inner_write = Arc::clone(inner);
    let status_cb_write = Arc::clone(on_status);
    let write_handler = TypedEventHandler::<GattLocalCharacteristic, GattWriteRequestedEventArgs>::new(
        move |_sender, args| {
            let Some(args) = args.as_ref() else {
                return Ok(());
            };
            let deferral = args.GetDeferral().ok();
            let session_opt = args.Session().ok();
            let peer_id = session_opt
                .as_ref()
                .and_then(session_peer_id)
                .unwrap_or_else(|| "ble-peer".to_string());
            if let Some(session) = session_opt {
                track_active_session(&inner_write, &peer_id, session, &status_cb_write);
            }
            if let Ok(req_op) = args.GetRequestAsync()
                && let Ok(request) = req_op.get()
                && let Ok(value) = request.Value()
            {
                let len = value.Length().unwrap_or(0) as usize;
                if len > 0
                    && let Ok(reader) = DataReader::FromBuffer(&value)
                {
                    let mut frame = vec![0u8; len];
                    if reader.ReadBytes(&mut frame).is_ok() {
                        if request.Option().ok() == Some(GattWriteOption::WriteWithResponse) {
                            let _ = request.Respond();
                        }
                        if let Some(envelope) = assembler.append(&peer_id, &frame) {
                            on_envelope(envelope);
                        }
                    }
                }
            }
            if let Some(d) = deferral {
                let _ = d.Complete();
            }
            Ok(())
        },
    );
    let write_token = write_char
        .WriteRequested(&write_handler)
        .map_err(|e| format!("注册写入回调失败: {e}"))?;

    // Status / Keepalive characteristic (7C5A0003: Read + Notify)
    let status_params = GattLocalCharacteristicParameters::new()
        .map_err(|e| format!("初始化状态特征参数失败: {e}"))?;
    status_params
        .SetCharacteristicProperties(
            GattCharacteristicProperties::Read | GattCharacteristicProperties::Notify,
        )
        .map_err(|e| format!("设置状态特征属性失败: {e}"))?;
    status_params
        .SetReadProtectionLevel(GattProtectionLevel::Plain)
        .map_err(|e| format!("设置状态特征保护级别失败: {e}"))?;
    status_params
        .SetWriteProtectionLevel(GattProtectionLevel::Plain)
        .map_err(|e| format!("设置状态特征写入保护级别失败: {e}"))?;

    let status_res = service
        .CreateCharacteristicAsync(BLE_STATUS_CHAR_UUID, &status_params)
        .map_err(|e| format!("创建状态特征失败: {e}"))?
        .get()
        .map_err(|e| format!("创建状态特征失败: {e}"))?;
    if status_res.Error().unwrap_or(BluetoothError::OtherError) != BluetoothError::Success {
        return Err("创建状态特征失败".to_string());
    }
    let status_char = status_res
        .Characteristic()
        .map_err(|e| format!("获取状态特征失败: {e}"))?;

    let dev_name_read = device_name.clone();
    let inner_read = Arc::clone(inner);
    let status_cb_read = Arc::clone(on_status);
    let read_handler =
        TypedEventHandler::<GattLocalCharacteristic, GattReadRequestedEventArgs>::new(
            move |_sender, args| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let deferral = args.GetDeferral().ok();
                if let Ok(session) = args.Session()
                    && let Some(peer_id) = session_peer_id(&session)
                {
                    track_active_session(&inner_read, &peer_id, session, &status_cb_read);
                }
                if let Ok(req_op) = args.GetRequestAsync()
                    && let Ok(request) = req_op.get()
                    && let Ok(writer) = DataWriter::new()
                    && writer.WriteBytes(dev_name_read.as_bytes()).is_ok()
                    && let Ok(buf) = writer.DetachBuffer()
                {
                    let _ = request.RespondWithValue(&buf);
                }
                if let Some(d) = deferral {
                    let _ = d.Complete();
                }
                Ok(())
            },
        );
    let read_token = status_char
        .ReadRequested(&read_handler)
        .map_err(|e| format!("注册状态读取回调失败: {e}"))?;

    let inner_sub = Arc::clone(inner);
    let status_cb_sub = Arc::clone(on_status);
    let sub_handler =
        TypedEventHandler::<GattLocalCharacteristic, windows::core::IInspectable>::new(
            move |_sender, _| {
                report_current_status(&inner_sub, &status_cb_sub);
                Ok(())
            },
        );
    let sub_token = status_char
        .SubscribedClientsChanged(&sub_handler)
        .map_err(|e| format!("注册订阅状态回调失败: {e}"))?;

    let inner_adv = Arc::clone(inner);
    let status_cb_adv = Arc::clone(on_status);
    let adv_handler = TypedEventHandler::<
        GattServiceProvider,
        GattServiceProviderAdvertisementStatusChangedEventArgs,
    >::new(move |_sender, args| {
        let Some(args) = args.as_ref() else {
            return Ok(());
        };
        let status = args
            .Status()
            .unwrap_or(GattServiceProviderAdvertisementStatus::Stopped);
        if status == GattServiceProviderAdvertisementStatus::Started {
            report_current_status(&inner_adv, &status_cb_adv);
        } else if status == GattServiceProviderAdvertisementStatus::Aborted {
            let err = args.Error().unwrap_or(BluetoothError::OtherError);
            status_cb_adv(format!("广播中止 ({err:?})"));
        } else {
            status_cb_adv("已停止".to_string());
        }
        Ok(())
    });
    let adv_token = provider
        .AdvertisementStatusChanged(&adv_handler)
        .map_err(|e| format!("注册广播状态回调失败: {e}"))?;

    let adv_params = GattServiceProviderAdvertisingParameters::new()
        .map_err(|e| format!("初始化广播参数失败: {e}"))?;
    adv_params
        .SetIsDiscoverable(true)
        .map_err(|e| format!("设置可发现失败: {e}"))?;
    adv_params
        .SetIsConnectable(true)
        .map_err(|e| format!("设置可连接失败: {e}"))?;

    // Commit state before StartAdvertising so immediate AdvertisementStatusChanged /
    // SubscribedClientsChanged / WriteRequested callbacks observe running=true and status_char.
    {
        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation != generation {
            drop(guard);
            let _ = write_char.RemoveWriteRequested(write_token);
            let _ = status_char.RemoveReadRequested(read_token);
            let _ = status_char.RemoveSubscribedClientsChanged(sub_token);
            let _ = provider.RemoveAdvertisementStatusChanged(adv_token);
            return Ok(());
        }
        guard.provider = Some(provider.clone());
        guard.write_char = Some(write_char.clone());
        guard.status_char = Some(status_char.clone());
        guard.write_token = Some(write_token);
        guard.read_token = Some(read_token);
        guard.sub_token = Some(sub_token);
        guard.adv_token = Some(adv_token);
        guard.running = true;
    }

    if let Err(e) = provider.StartAdvertisingWithParameters(&adv_params) {
        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation == generation {
            guard.provider = None;
            guard.write_char = None;
            guard.status_char = None;
            guard.write_token = None;
            guard.read_token = None;
            guard.sub_token = None;
            guard.adv_token = None;
            guard.running = false;
        }
        drop(guard);

        let _ = write_char.RemoveWriteRequested(write_token);
        let _ = status_char.RemoveReadRequested(read_token);
        let _ = status_char.RemoveSubscribedClientsChanged(sub_token);
        let _ = provider.RemoveAdvertisementStatusChanged(adv_token);
        return Err(format!("启动 BLE 广播失败: {e}"));
    }

    report_current_status(inner, on_status);
    Ok(())
}

fn session_peer_id(session: &GattSession) -> Option<String> {
    session
        .DeviceId()
        .ok()
        .and_then(|d| d.Id().ok())
        .map(|id| id.to_string_lossy())
        .filter(|id| !id.is_empty())
}

// Track peers that actively communicate over GATT even if they did not subscribe to
// 7C5A0003 Notify (e.g. stale Android GATT cache or older mobile client), and clear
// them automatically once the underlying BLE link closes.
fn track_active_session(
    inner: &Arc<Mutex<BleInner>>,
    peer_id: &str,
    session: GattSession,
    on_status: &StatusCallback,
) {
    if session.SessionStatus().ok() == Some(GattSessionStatus::Closed) {
        return;
    }

    let existing_session = {
        let guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.running {
            return;
        }
        guard.active_sessions.get(peer_id).map(|t| t.session.clone())
    };
    if let Some(existing) = existing_session
        && existing.SessionStatus().ok() == Some(GattSessionStatus::Active)
    {
        return;
    }

    let seq = {
        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.running {
            return;
        }
        guard.next_session_seq = guard.next_session_seq.wrapping_add(1);
        guard.next_session_seq
    };

    let inner_closed = Arc::clone(inner);
    let peer_key = peer_id.to_string();
    let status_cb_closed = Arc::clone(on_status);
    let closed_handler =
        TypedEventHandler::<GattSession, GattSessionStatusChangedEventArgs>::new(
            move |_sender, args| {
                let closed = args
                    .as_ref()
                    .and_then(|a| a.Status().ok())
                    .map(|s| s == GattSessionStatus::Closed)
                    .unwrap_or(false);
                if !closed {
                    return Ok(());
                }
                let removed = {
                    let mut guard = inner_closed.lock().unwrap_or_else(|e| e.into_inner());
                    match guard.active_sessions.get(&peer_key) {
                        Some(t) if t.seq == seq => guard.active_sessions.remove(&peer_key),
                        _ => None,
                    }
                };
                if let Some(tracked) = removed {
                    if let Some(tok) = tracked.status_token {
                        let _ = tracked.session.RemoveSessionStatusChanged(tok);
                    }
                    report_current_status(&inner_closed, &status_cb_closed);
                }
                Ok(())
            },
        );
    let status_token = session.SessionStatusChanged(&closed_handler).ok();

    if session.SessionStatus().ok() == Some(GattSessionStatus::Closed) {
        if let Some(tok) = status_token {
            let _ = session.RemoveSessionStatusChanged(tok);
        }
        return;
    }

    let prev = {
        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.running {
            drop(guard);
            if let Some(tok) = status_token {
                let _ = session.RemoveSessionStatusChanged(tok);
            }
            return;
        }
        guard.active_sessions.insert(
            peer_id.to_string(),
            TrackedSession {
                seq,
                session,
                status_token,
            },
        )
    };
    if let Some(old) = prev
        && let Some(tok) = old.status_token
    {
        let _ = old.session.RemoveSessionStatusChanged(tok);
    }

    report_current_status(inner, on_status);
}

fn report_current_status(inner: &Arc<Mutex<BleInner>>, on_status: &StatusCallback) {
    let (running, status_char, session_snapshot) = {
        let guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        let snap: Vec<(String, u64, GattSession)> = guard
            .active_sessions
            .iter()
            .map(|(k, v)| (k.clone(), v.seq, v.session.clone()))
            .collect();
        (guard.running, guard.status_char.clone(), snap)
    };

    let mut peers = HashSet::<String>::new();

    if let Some(ch) = status_char
        && let Ok(clients) = ch.SubscribedClients()
        && let Ok(size) = clients.Size()
    {
        for i in 0..size {
            let peer_id = clients
                .GetAt(i)
                .ok()
                .and_then(|c| c.Session().ok())
                .and_then(|s| session_peer_id(&s))
                .unwrap_or_else(|| format!("sub-{i}"));
            peers.insert(peer_id);
        }
    }

    let mut stale_keys = Vec::new();
    for (peer_id, seq, session) in session_snapshot {
        if session.SessionStatus().ok() == Some(GattSessionStatus::Active) {
            peers.insert(peer_id);
        } else {
            stale_keys.push((peer_id, seq));
        }
    }

    if !stale_keys.is_empty() {
        let mut removed = Vec::new();
        {
            let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
            for (peer_id, seq) in stale_keys {
                if guard
                    .active_sessions
                    .get(&peer_id)
                    .is_some_and(|t| t.seq == seq)
                    && let Some(t) = guard.active_sessions.remove(&peer_id)
                {
                    removed.push(t);
                }
            }
        }
        for t in removed {
            if let Some(tok) = t.status_token {
                let _ = t.session.RemoveSessionStatusChanged(tok);
            }
        }
    }

    report_status(running, peers.len() as u32, on_status);
}

fn report_status(running: bool, peer_count: u32, on_status: &StatusCallback) {
    if peer_count > 0 {
        on_status(format!("已连接 ({peer_count} 台手机)"));
    } else if running {
        on_status("广播中（未连接）".to_string());
    } else {
        on_status("已关闭".to_string());
    }
}
