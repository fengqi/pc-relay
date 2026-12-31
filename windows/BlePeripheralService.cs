using System.Text;
using Windows.Devices.Bluetooth;
using Windows.Devices.Bluetooth.GenericAttributeProfile;
using Windows.Storage.Streams;

namespace PCRelayWindows;

internal sealed class BlePeripheralService : IDisposable
{
    private readonly BleChunkAssembler _assembler = new();
    private readonly Action<byte[]> _onEnvelope;
    private readonly Action<string> _onStatusChange;

    private GattServiceProvider? _provider;
    private GattLocalCharacteristic? _writeChar;
    private bool _running;

    public BlePeripheralService(Action<byte[]> onEnvelope, Action<string> onStatusChange)
    {
        _onEnvelope = onEnvelope;
        _onStatusChange = onStatusChange;
    }

    public async Task StartAsync(string deviceName)
    {
        Stop();

        try
        {
            var adapter = await BluetoothAdapter.GetDefaultAsync();
            if (adapter == null)
            {
                _onStatusChange("未检测到蓝牙适配器");
                return;
            }
            if (!adapter.IsPeripheralRoleSupported)
            {
                _onStatusChange("当前蓝牙硬件不支持 BLE 外设模式");
                return;
            }

            var providerResult = await GattServiceProvider.CreateAsync(ProtocolConstants.BleServiceUuid);
            if (providerResult.Error != BluetoothError.Success || providerResult.ServiceProvider == null)
            {
                _onStatusChange($"创建 GATT 服务失败: {providerResult.Error}");
                return;
            }

            _provider = providerResult.ServiceProvider;

            var writeParams = new GattLocalCharacteristicParameters
            {
                CharacteristicProperties = GattCharacteristicProperties.Write | GattCharacteristicProperties.WriteWithoutResponse,
                WriteProtectionLevel = GattProtectionLevel.Plain
            };
            var writeResult = await _provider.Service.CreateCharacteristicAsync(
                ProtocolConstants.BleWriteCharUuid,
                writeParams
            );
            if (writeResult.Error != BluetoothError.Success || writeResult.Characteristic == null)
            {
                _onStatusChange($"创建写入特征失败: {writeResult.Error}");
                Stop();
                return;
            }
            _writeChar = writeResult.Characteristic;
            _writeChar.WriteRequested += OnWriteRequested;

            var statusWriter = new DataWriter();
            statusWriter.WriteBytes(Encoding.UTF8.GetBytes(deviceName));
            var statusParams = new GattLocalCharacteristicParameters
            {
                CharacteristicProperties = GattCharacteristicProperties.Read,
                ReadProtectionLevel = GattProtectionLevel.Plain,
                StaticValue = statusWriter.DetachBuffer()
            };
            await _provider.Service.CreateCharacteristicAsync(
                ProtocolConstants.BleStatusCharUuid,
                statusParams
            );

            _provider.AdvertisementStatusChanged += OnAdvertisementStatusChanged;
            _provider.StartAdvertising(new GattServiceProviderAdvertisingParameters
            {
                IsDiscoverable = true,
                IsConnectable = true
            });

            _running = true;
            _onStatusChange("广播中");
        }
        catch (Exception ex)
        {
            _onStatusChange($"启动异常: {ex.Message}");
            Stop();
        }
    }

    public void Stop()
    {
        if (_writeChar != null)
        {
            _writeChar.WriteRequested -= OnWriteRequested;
            _writeChar = null;
        }
        if (_provider != null)
        {
            _provider.AdvertisementStatusChanged -= OnAdvertisementStatusChanged;
            try
            {
                _provider.StopAdvertising();
            }
            catch
            {
                // Ignore errors during teardown.
            }
            _provider = null;
        }
        _running = false;
        _onStatusChange("已关闭");
    }

    public async Task RestartIfRunningAsync(string deviceName)
    {
        if (_running)
        {
            await StartAsync(deviceName);
        }
    }

    private void OnAdvertisementStatusChanged(GattServiceProvider sender, GattServiceProviderAdvertisementStatusChangedEventArgs args)
    {
        var label = args.Status switch
        {
            GattServiceProviderAdvertisementStatus.Started => "广播中",
            GattServiceProviderAdvertisementStatus.Aborted => $"广播中止 ({args.Error})",
            GattServiceProviderAdvertisementStatus.Stopped => "已停止",
            _ => args.Status.ToString()
        };
        _onStatusChange(label);
    }

    private async void OnWriteRequested(GattLocalCharacteristic sender, GattWriteRequestedEventArgs args)
    {
        using var deferral = args.GetDeferral();
        try
        {
            var request = await args.GetRequestAsync();
            if (request == null)
            {
                return;
            }

            var frame = new byte[request.Value.Length];
            DataReader.FromBuffer(request.Value).ReadBytes(frame);

            if (request.Option == GattWriteOption.WriteWithResponse)
            {
                request.Respond();
            }

            var peerId = args.Session?.DeviceId?.Id ?? "ble-peer";
            var fullEnvelope = _assembler.Append(peerId, frame);
            if (fullEnvelope != null)
            {
                _onEnvelope(fullEnvelope);
            }
        }
        catch
        {
            // Drop malformed or interrupted writes silently.
        }
    }

    public void Dispose()
    {
        Stop();
    }
}
