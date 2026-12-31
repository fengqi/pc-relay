import CoreBluetooth
import Foundation

final class BlePeripheralService: NSObject, @unchecked Sendable {
    private let queue = DispatchQueue(label: "me.fengqi.pcrelay.ble")
    private let assembler = BleChunkAssembler()
    private let serviceUUID = CBUUID(string: ProtocolConstants.bleServiceUUID)
    private let writeCharUUID = CBUUID(string: ProtocolConstants.bleWriteCharacteristicUUID)
    private let statusCharUUID = CBUUID(string: ProtocolConstants.bleStatusCharacteristicUUID)

    private var peripheralManager: CBPeripheralManager?
    private var serviceAdded = false
    private var desiredEnabled = false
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
            self.peripheralManager?.stopAdvertising()
            self.onStatusChange("已关闭")
        }
    }

    func handleSystemWake() {
        queue.async {
            guard self.desiredEnabled, let pm = self.peripheralManager, pm.state == .poweredOn else { return }
            pm.stopAdvertising()
            self.startAdvertisingOnQueue(pm)
        }
    }

    private func syncStateOnQueue() {
        guard let pm = peripheralManager else { return }
        guard desiredEnabled else {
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
        let statusChar = CBMutableCharacteristic(
            type: statusCharUUID,
            properties: [.read],
            value: Data(deviceName.utf8),
            permissions: [.readable]
        )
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
            onStatusChange("广播失败: \(error.localizedDescription)")
            return
        }
        onStatusChange("广播中")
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
