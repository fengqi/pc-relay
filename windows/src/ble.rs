use std::sync::{Arc, Mutex};
use windows::Devices::Bluetooth::{BluetoothAdapter, BluetoothError};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristicProperties, GattLocalCharacteristic, GattLocalCharacteristicParameters,
    GattProtectionLevel, GattReadRequestedEventArgs, GattServiceProvider,
    GattServiceProviderAdvertisementStatus, GattServiceProviderAdvertisementStatusChangedEventArgs,
    GattServiceProviderAdvertisingParameters, GattWriteOption, GattWriteRequestedEventArgs,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::ble_assembler::BleChunkAssembler;
use crate::config::{BLE_SERVICE_UUID, BLE_STATUS_CHAR_UUID, BLE_WRITE_CHAR_UUID};

pub type EnvelopeCallback = Arc<dyn Fn(Vec<u8>) + Send + Sync>;
pub type StatusCallback = Arc<dyn Fn(String) + Send + Sync>;

struct BleInner {
    provider: Option<GattServiceProvider>,
    write_char: Option<GattLocalCharacteristic>,
    status_char: Option<GattLocalCharacteristic>,
    write_token: Option<i64>,
    read_token: Option<i64>,
    sub_token: Option<i64>,
    adv_token: Option<i64>,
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
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.device_name = device_name.clone();
        }

        let inner = Arc::clone(&self.inner);
        let assembler = Arc::clone(&self.assembler);
        let on_envelope = Arc::clone(&self.on_envelope);
        let on_status = Arc::clone(&self.on_status);

        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Err(msg) = start_on_mta(inner, assembler, device_name, on_envelope, &on_status) {
                on_status(msg);
            }
            unsafe {
                CoUninitialize();
            }
        });
    }

    pub fn stop(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let write_tok = guard.write_token.take();
        let read_tok = guard.read_token.take();
        let sub_tok = guard.sub_token.take();
        let adv_tok = guard.adv_token.take();
        let write_char = guard.write_char.take();
        let status_char = guard.status_char.take();
        let provider = guard.provider.take();
        guard.running = false;
        drop(guard);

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
    inner: Arc<Mutex<BleInner>>,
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

    let write_handler = TypedEventHandler::<GattLocalCharacteristic, GattWriteRequestedEventArgs>::new(
        move |_sender, args| {
            let Some(args) = args.as_ref() else {
                return Ok(());
            };
            let deferral = args.GetDeferral().ok();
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
                        let peer_id = args
                            .Session()
                            .ok()
                            .and_then(|s| s.DeviceId().ok())
                            .and_then(|d| d.Id().ok())
                            .map(|id| id.to_string_lossy())
                            .unwrap_or_else(|| "ble-peer".to_string());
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

    let mut status_char_opt = None;
    let mut read_token_opt = None;
    let mut sub_token_opt = None;

    if let Ok(op) = service.CreateCharacteristicAsync(BLE_STATUS_CHAR_UUID, &status_params)
        && let Ok(res) = op.get()
        && res.Error().ok() == Some(BluetoothError::Success)
        && let Ok(status_char) = res.Characteristic()
    {
        let dev_name_read = device_name.clone();
        let read_handler =
            TypedEventHandler::<GattLocalCharacteristic, GattReadRequestedEventArgs>::new(
                move |_sender, args| {
                    let Some(args) = args.as_ref() else {
                        return Ok(());
                    };
                    let deferral = args.GetDeferral().ok();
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
        read_token_opt = status_char.ReadRequested(&read_handler).ok();

        let inner_sub = Arc::clone(&inner);
        let status_cb_sub = Arc::clone(on_status);
        let sub_handler =
            TypedEventHandler::<GattLocalCharacteristic, windows::core::IInspectable>::new(
                move |sender, _| {
                    let count = sender
                        .as_ref()
                        .and_then(|c| c.SubscribedClients().ok())
                        .and_then(|list| list.Size().ok())
                        .unwrap_or(0);
                    let running = inner_sub
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .running;
                    report_status(running, count, &status_cb_sub);
                    Ok(())
                },
            );
        sub_token_opt = status_char.SubscribedClientsChanged(&sub_handler).ok();
        status_char_opt = Some(status_char);
    }

    let inner_adv = Arc::clone(&inner);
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
            let (running, count) = {
                let guard = inner_adv.lock().unwrap_or_else(|e| e.into_inner());
                let cnt = guard
                    .status_char
                    .as_ref()
                    .and_then(|c| c.SubscribedClients().ok())
                    .and_then(|l| l.Size().ok())
                    .unwrap_or(0);
                (guard.running, cnt)
            };
            report_status(running, count, &status_cb_adv);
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
    provider
        .StartAdvertisingWithParameters(&adv_params)
        .map_err(|e| format!("启动 BLE 广播失败: {e}"))?;

    {
        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.provider = Some(provider);
        guard.write_char = Some(write_char);
        guard.status_char = status_char_opt;
        guard.write_token = Some(write_token);
        guard.read_token = read_token_opt;
        guard.sub_token = sub_token_opt;
        guard.adv_token = Some(adv_token);
        guard.running = true;
    }

    report_status(true, 0, on_status);
    Ok(())
}

fn report_status(running: bool, subscriber_count: u32, on_status: &StatusCallback) {
    if subscriber_count > 0 {
        on_status(format!("已连接 ({subscriber_count} 台手机)"));
    } else if running {
        on_status("广播中（未连接）".to_string());
    } else {
        on_status("已关闭".to_string());
    }
}
