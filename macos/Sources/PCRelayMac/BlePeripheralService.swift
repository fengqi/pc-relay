import CoreBluetooth
import Foundation

final class BlePeripheralService: NSObject, @unchecked Sendable {
    private let queue = DispatchQueue(label: "me.fengqi.pcrelay.ble")
    private let assembler = BleChunkAssembler()
    private let serviceUUID = CBUUID(string: ProtocolConstants.bleServiceUUID)
    private let writeCharUUID = CBUUID(string: ProtocolConstants.bleWriteCharacteristicUUID)
    private let statusCharUUID = CBUUID(string: ProtocolConstants.bleStatusCharacteristicUUID)

    private var peripheralManager: CBPeripheralManager?
    private var statusCharacteristic: CBMutableCharacteristic?
    private var keepaliveTimer: DispatchSourceTimer?
    private var serviceAdded = false
    private var desiredEnabled = false
    private var isAdvertising = false
    private var subscribedCentrals: Set<UUID> = []
    private var deviceName: String

    private let onEnvelope: @Sendable (Data) -> Void
    private let onStatusChange: @Sendable (String) -> Void

    init(
        deviceName: String,
        onEnvelope: @escaping @Sendable (Data) -> Void,
        onStatusChange: @escaping @Sendable (String) -> Void
    ) {
        self.deviceName = deviceName
        self.onEnvelope = onEnvelope
        self.onStatusChange = onStatusChange
        super.init()
    }

    func start(deviceName: String) {
        queue.async {
            self.deviceName = deviceName
            self.desiredEnabled = true
            if self.peripheralManager == nil {
                self.peripheralManager = CBPeripheralManager(delegate: self, queue: self.queue)
            } else {
                self.syncStateOnQueue()
            }
        }
    }

    func stop() {
        queue.async {
            self.desiredEnabled = false
            self.isAdvertising = false
            self.subscribedCentrals.removeAll()
            self.stopKeepaliveOnQueue()
            self.peripheralManager?.stopAdvertising()
            self.onStatusChange("已关闭")
        }
    }

    func handleSystemWake() {
        queue.async {
            guard self.desiredEnabled, let pm = self.peripheralManager, pm.state == .poweredOn else { return }
            self.subscribedCentrals.removeAll()
            self.stopKeepaliveOnQueue()
            pm.stopAdvertising()
            self.startAdvertisingOnQueue(pm)
        }
    }

    private func syncStateOnQueue() {
        guard let pm = peripheralManager else { return }
        guard desiredEnabled else {
            isAdvertising = false
            subscribedCentrals.removeAll()
            pm.stopAdvertising()
            onStatusChange("已关闭")
            return
        }

        switch pm.state {
        case .poweredOn:
            if !serviceAdded {
                registerServiceOnQueue(pm)
            } else {
                startAdvertisingOnQueue(pm)
            }
        case .poweredOff:
            isAdvertising = false
            subscribedCentrals.removeAll()
            onStatusChange("系统蓝牙未开启")
        case .unauthorized:
            onStatusChange("未授予蓝牙权限")
        case .unsupported:
            onStatusChange("设备不支持 BLE 外设")
        default:
            onStatusChange("初始化中...")
        }
    }

    private func registerServiceOnQueue(_ pm: CBPeripheralManager) {
        pm.removeAllServices()
        let writeChar = CBMutableCharacteristic(
            type: writeCharUUID,
            properties: [.write, .writeWithoutResponse],
            value: nil,
            permissions: [.writeable]
        )
        // CoreBluetooth requires `value: nil` whenever `.notify` is included.
        let statusChar = CBMutableCharacteristic(
            type: statusCharUUID,
            properties: [.read, .notify],
            value: nil,
            permissions: [.readable]
        )
        self.statusCharacteristic = statusChar
        let service = CBMutableService(type: serviceUUID, primary: true)
        service.characteristics = [writeChar, statusChar]
        pm.add(service)
    }

    private func startAdvertisingOnQueue(_ pm: CBPeripheralManager) {
        let localName = String(deviceName.prefix(20))
        pm.startAdvertising([
            CBAdvertisementDataServiceUUIDsKey: [serviceUUID],
            CBAdvertisementDataLocalNameKey: localName,
        ])
    }

    private func reportOnlineStatusOnQueue() {
        if !subscribedCentrals.isEmpty {
            startKeepaliveOnQueue()
            onStatusChange("已连接 (\(subscribedCentrals.count) 台手机)")
        } else {
            stopKeepaliveOnQueue()
            if isAdvertising {
                onStatusChange("广播中（未连接）")
            } else {
                onStatusChange("已关闭")
            }
        }
    }

    private func startKeepaliveOnQueue() {
        guard keepaliveTimer == nil else { return }
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now() + 25, repeating: 25)
        timer.setEventHandler { [weak self] in
            guard let self,
                  let pm = self.peripheralManager,
                  let char = self.statusCharacteristic,
                  !self.subscribedCentrals.isEmpty
            else { return }
            _ = pm.updateValue(Data([0x01]), for: char, onSubscribedCentrals: nil)
        }
        keepaliveTimer = timer
        timer.resume()
    }

    private func stopKeepaliveOnQueue() {
        keepaliveTimer?.cancel()
        keepaliveTimer = nil
    }
}

extension BlePeripheralService: CBPeripheralManagerDelegate {
    func peripheralManagerDidUpdateState(_ peripheral: CBPeripheralManager) {
        syncStateOnQueue()
    }

    func peripheralManager(_ peripheral: CBPeripheralManager, didAdd service: CBService, error: Error?) {
        if let error {
            onStatusChange("服务注册失败: \(error.localizedDescription)")
            return
        }
        serviceAdded = true
        if desiredEnabled {
            startAdvertisingOnQueue(peripheral)
        }
    }

    func peripheralManagerDidStartAdvertising(_ peripheral: CBPeripheralManager, error: Error?) {
        if let error {
            isAdvertising = false
            onStatusChange("广播失败: \(error.localizedDescription)")
            return
        }
        isAdvertising = true
        reportOnlineStatusOnQueue()
    }

    func peripheralManager(
        _ peripheral: CBPeripheralManager,
        central: CBCentral,
        didSubscribeTo characteristic: CBCharacteristic
    ) {
        guard characteristic.uuid == statusCharUUID else { return }
        subscribedCentrals.insert(central.identifier)
        reportOnlineStatusOnQueue()
    }

    func peripheralManager(
        _ peripheral: CBPeripheralManager,
        central: CBCentral,
        didUnsubscribeFrom characteristic: CBCharacteristic
    ) {
        guard characteristic.uuid == statusCharUUID else { return }
        subscribedCentrals.remove(central.identifier)
        reportOnlineStatusOnQueue()
    }

    func peripheralManager(_ peripheral: CBPeripheralManager, didReceiveRead request: CBATTRequest) {
        guard request.characteristic.uuid == statusCharUUID else {
            peripheral.respond(to: request, withResult: .attributeNotFound)
            return
        }
        let payload = Data(deviceName.utf8)
        guard request.offset <= payload.count else {
            peripheral.respond(to: request, withResult: .invalidOffset)
            return
        }
        request.value = payload.subdata(in: request.offset..<payload.count)
        peripheral.respond(to: request, withResult: .success)
    }

    func peripheralManager(_ peripheral: CBPeripheralManager, didReceiveWrite requests: [CBATTRequest]) {
        for request in requests {
            guard request.characteristic.uuid == writeCharUUID, let value = request.value else {
                peripheral.respond(to: request, withResult: .attributeNotFound)
                continue
            }
            let peerID = request.central.identifier.uuidString
            peripheral.respond(to: request, withResult: .success)

            if let fullEnvelope = assembler.append(peerID: peerID, frame: value) {
                onEnvelope(fullEnvelope)
            }
        }
    }
}
