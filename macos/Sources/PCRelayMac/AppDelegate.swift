import AppKit
import CoreGraphics
import CoreImage
import CoreImage.CIFilterBuiltins
import Darwin
import Foundation

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var statusItem: NSStatusItem!
    private var bleStatusMenuItem: NSMenuItem!
    private var relayStatusMenuItem: NSMenuItem!
    private var bleToggleItem: NSMenuItem!
    private var relayToggleItem: NSMenuItem!
    private var pauseWhenLockedToggleItem: NSMenuItem!

    private var bleActive = false
    private var relayActive = false
    private var config = AppConfig.loadOrCreate()
    private let deduplicator = NotificationDeduplicator()
    private let notifier = DesktopNotifier()
    private var bleService: BlePeripheralService?
    private var relayClient: RelayClient?
    private var wakeObserver: NSObjectProtocol?
    private var instanceLockFD: Int32 = -1

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard acquireSingleInstanceLock() else {
            NSApp.terminate(nil)
            return
        }
        NSApp.setActivationPolicy(.accessory)
        setupMenuBar()
        setupTransports()
        observeSystemWake()
    }

    func applicationWillTerminate(_ notification: Notification) {
        bleService?.stop()
        relayClient?.stop()
        if let wakeObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(wakeObserver)
        }
        if instanceLockFD >= 0 {
            Darwin.close(instanceLockFD)
            instanceLockFD = -1
        }
    }

    /// Holds an exclusive flock on a per-user lock file so only one instance runs,
    /// covering both Finder `.app` launches and direct CLI/duplicate-bundle launches.
    private func acquireSingleInstanceLock() -> Bool {
        let dir = AppConfig.configFileURL().deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let lockPath = dir.appendingPathComponent("instance.lock").path
        let fd = Darwin.open(lockPath, O_CREAT | O_RDWR, 0o600)
        guard fd >= 0 else { return true }
        if Darwin.flock(fd, LOCK_EX | LOCK_NB) != 0 {
            Darwin.close(fd)
            return false
        }
        instanceLockFD = fd
        return true
    }

    private func setupMenuBar() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        updateStatusBarIcon()

        let menu = NSMenu()

        bleStatusMenuItem = NSMenuItem(title: "BLE: 初始化中...", action: nil, keyEquivalent: "")
        bleStatusMenuItem.isEnabled = false
        menu.addItem(bleStatusMenuItem)

        relayStatusMenuItem = NSMenuItem(title: "Relay: 初始化中...", action: nil, keyEquivalent: "")
        relayStatusMenuItem.isEnabled = false
        menu.addItem(relayStatusMenuItem)

        menu.addItem(.separator())

        bleToggleItem = NSMenuItem(title: "启用蓝牙接收 (BLE)", action: #selector(toggleBle), keyEquivalent: "")
        bleToggleItem.target = self
        bleToggleItem.state = config.bleEnabled ? .on : .off
        menu.addItem(bleToggleItem)

        relayToggleItem = NSMenuItem(title: "启用中转接收 (Relay)", action: #selector(toggleRelay), keyEquivalent: "")
        relayToggleItem.target = self
        relayToggleItem.state = config.relayEnabled ? .on : .off
        menu.addItem(relayToggleItem)

        pauseWhenLockedToggleItem = NSMenuItem(title: "锁屏时暂停转发", action: #selector(togglePauseWhenLocked), keyEquivalent: "")
        pauseWhenLockedToggleItem.target = self
        pauseWhenLockedToggleItem.state = config.pauseWhenLocked ? .on : .off
        menu.addItem(pauseWhenLockedToggleItem)

        menu.addItem(.separator())

        let qrItem = NSMenuItem(title: "显示配对二维码...", action: #selector(showPairingQRCode), keyEquivalent: "")
        qrItem.target = self
        menu.addItem(qrItem)

        let copyItem = NSMenuItem(title: "复制配对码 (pcrelay://...)", action: #selector(copyPairingURI), keyEquivalent: "c")
        copyItem.target = self
        menu.addItem(copyItem)

        let importItem = NSMenuItem(title: "导入配对码...", action: #selector(importPairingURI), keyEquivalent: "")
        importItem.target = self
        menu.addItem(importItem)

        let relayCfgItem = NSMenuItem(title: "配置 Relay 地址与令牌...", action: #selector(configureRelay), keyEquivalent: "")
        relayCfgItem.target = self
        menu.addItem(relayCfgItem)

        let regenItem = NSMenuItem(title: "重新生成配对密钥...", action: #selector(regenerateCredentials), keyEquivalent: "")
        regenItem.target = self
        menu.addItem(regenItem)

        menu.addItem(.separator())

        let testItem = NSMenuItem(title: "发送测试通知", action: #selector(sendTestNotification), keyEquivalent: "")
        testItem.target = self
        menu.addItem(testItem)

        let quitItem = NSMenuItem(title: "退出 PC Relay", action: #selector(quitApp), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)

        statusItem.menu = menu
    }

    private func setupTransports() {
        bleService = BlePeripheralService(
            deviceName: config.deviceName,
            onEnvelope: { [weak self] data in
                Task { @MainActor in
                    self?.handleEncryptedEnvelope(data, source: "BLE")
                }
            },
            onStatusChange: { [weak self] status in
                Task { @MainActor in
                    self?.bleStatusMenuItem.title = "BLE: \(status)"
                    self?.bleActive = status.hasPrefix("已连接")
                    self?.updateStatusBarIcon()
                }
            }
        )

        relayClient = RelayClient(
            onEnvelope: { [weak self] data in
                Task { @MainActor in
                    self?.handleEncryptedEnvelope(data, source: "Relay")
                }
            },
            onStatusChange: { [weak self] status in
                Task { @MainActor in
                    self?.relayStatusMenuItem.title = "Relay: \(status)"
                    self?.relayActive = (status == "已连接")
                    self?.updateStatusBarIcon()
                }
            }
        )

        applyTransportConfig()
    }

    private func updateStatusBarIcon() {
        guard let button = statusItem?.button else { return }
        button.image = MenuBarIcon.make(active: bleActive || relayActive)
        button.image?.accessibilityDescription = "PC Relay"
    }

    private func applyTransportConfig() {
        pauseWhenLockedToggleItem.state = config.pauseWhenLocked ? .on : .off
        syncBle()
        syncRelay()
    }

    private func syncBle() {
        bleToggleItem.state = config.bleEnabled ? .on : .off
        if config.bleEnabled {
            bleService?.start(deviceName: config.deviceName)
        } else {
            bleService?.stop()
        }
    }

    private func syncRelay() {
        relayToggleItem.state = config.relayEnabled ? .on : .off
        if config.relayEnabled {
            relayClient?.start(config: config)
        } else {
            relayClient?.stop()
        }
    }

    private func observeSystemWake() {
        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor in
                self?.bleService?.handleSystemWake()
                self?.relayClient?.reconnectIfRunning()
            }
        }
    }

    private func handleEncryptedEnvelope(_ envelope: Data, source: String) {
        if config.pauseWhenLocked && isScreenLocked() { return }
        guard let keyData = config.e2eeKeyData else { return }
        guard let payload = try? EnvelopeCrypto.decrypt(envelope: envelope, keyData: keyData) else { return }
        guard deduplicator.shouldAccept(id: payload.id) else { return }

        notifier.present(
            appName: payload.app,
            title: payload.title,
            body: payload.text,
            source: source
        )
    }

    private func isScreenLocked() -> Bool {
        guard let dict = CGSessionCopyCurrentDictionary() as? [String: Any] else {
            return false
        }
        return (dict["CGSSessionScreenIsLocked"] as? NSNumber)?.boolValue == true
    }

    @objc private func toggleBle() {
        config.bleEnabled.toggle()
        config.save()
        syncBle()
    }

    @objc private func toggleRelay() {
        config.relayEnabled.toggle()
        config.save()
        syncRelay()
    }

    @objc private func togglePauseWhenLocked() {
        config.pauseWhenLocked.toggle()
        config.save()
        pauseWhenLockedToggleItem.state = config.pauseWhenLocked ? .on : .off
    }

    @objc private func showPairingQRCode() {
        NSApp.activate(ignoringOtherApps: true)
        let uri = config.pairingURI
        guard let qrImage = generateQRCodeImage(from: uri, size: 240) else {
            copyPairingURI()
            return
        }

        let alert = NSAlert()
        alert.messageText = "配对二维码"
        alert.informativeText = "在 Android 端点击「扫码导入配对码」扫描下方二维码，即可导入密钥与 Relay 配置。"

        let imageView = NSImageView(frame: NSRect(x: 0, y: 0, width: 240, height: 240))
        imageView.image = qrImage
        imageView.imageScaling = .scaleNone
        alert.accessoryView = imageView

        alert.addButton(withTitle: "关闭")
        alert.addButton(withTitle: "复制配对码")

        if alert.runModal() == .alertSecondButtonReturn {
            copyPairingURI()
        }
    }

    private func generateQRCodeImage(from text: String, size: CGFloat) -> NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }

        let scale = max(1, floor(size / max(output.extent.width, 1)))
        let scaled = output.transformed(by: CGAffineTransform(scaleX: scale, y: scale))
        // Render tiny QR codes on CPU to avoid initializing a resident Metal GPU context.
        let context = CIContext(options: [.useSoftwareRenderer: true])
        guard let cgImage = context.createCGImage(scaled, from: scaled.extent) else { return nil }
        return NSImage(cgImage: cgImage, size: NSSize(width: size, height: size))
    }

    @objc private func copyPairingURI() {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(config.pairingURI, forType: .string)
        notifier.present(appName: "PC Relay", title: "配对码已复制", body: "可直接粘贴到 Android 或另一台电脑导入", source: "本地")
    }

    @objc private func importPairingURI() {
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "导入配对码"
        alert.informativeText = "粘贴 pcrelay://v1?... 配对串，用于与手机或其他电脑共享密钥和通道。"
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 360, height: 24))
        field.placeholderString = "pcrelay://v1?channel=...&key=..."
        alert.accessoryView = field
        alert.addButton(withTitle: "导入")
        alert.addButton(withTitle: "取消")

        guard alert.runModal() == .alertFirstButtonReturn else { return }
        if config.applyPairingURI(field.stringValue) {
            config.save()
            syncRelay()
        } else {
            let err = NSAlert()
            err.messageText = "配对码格式无效"
            err.informativeText = "请确认以 pcrelay://v1? 开头且包含有效的 channel 与 32 字节 key。"
            err.runModal()
        }
    }

    @objc private func configureRelay() {
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "配置 Relay 服务"
        alert.informativeText = "填写自建 Go Relay 地址和可选 Bearer Token（留空则仅使用蓝牙）。"

        let stack = NSStackView(frame: NSRect(x: 0, y: 0, width: 360, height: 60))
        stack.orientation = .vertical
        stack.spacing = 8

        let urlField = NSTextField(string: config.relayURL)
        urlField.placeholderString = "例如 https://relay.example.com"
        let tokenField = NSTextField(string: config.relayToken)
        tokenField.placeholderString = "Relay Bearer Token（可选）"

        stack.addArrangedSubview(urlField)
        stack.addArrangedSubview(tokenField)
        alert.accessoryView = stack
        alert.addButton(withTitle: "保存")
        alert.addButton(withTitle: "取消")

        guard alert.runModal() == .alertFirstButtonReturn else { return }
        config.relayURL = urlField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        config.relayToken = tokenField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        config.save()
        syncRelay()
    }

    @objc private func regenerateCredentials() {
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "重新生成配对密钥？"
        alert.informativeText = "重新生成后，手机端和其他电脑需要重新导入新配对码才能解密通知。"
        alert.addButton(withTitle: "重新生成")
        alert.addButton(withTitle: "取消")
        guard alert.runModal() == .alertFirstButtonReturn else { return }

        config.regenerateCredentials()
        config.save()
        syncRelay()
    }

    @objc private func sendTestNotification() {
        notifier.present(appName: "PC Relay", title: "通知通道正常", body: "这是一条本地测试通知", source: "测试")
    }

    @objc private func quitApp() {
        NSApp.terminate(nil)
    }
}
