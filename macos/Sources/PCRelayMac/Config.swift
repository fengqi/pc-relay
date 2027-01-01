import Foundation
import Security

enum ProtocolConstants {
    static let bleServiceUUID = "7C5A0001-9E4B-4F3A-B2D1-8E6F1A2B3C4D"
    static let bleWriteCharacteristicUUID = "7C5A0002-9E4B-4F3A-B2D1-8E6F1A2B3C4D"
    static let bleStatusCharacteristicUUID = "7C5A0003-9E4B-4F3A-B2D1-8E6F1A2B3C4D"
}

struct AppConfig: Codable, Sendable {
    var channelID: String
    var e2eeKeyBase64URL: String
    var relayURL: String
    var relayToken: String
    var deviceName: String
    var bleEnabled: Bool
    var relayEnabled: Bool
    var pauseWhenLocked: Bool

    enum CodingKeys: String, CodingKey {
        case channelID
        case e2eeKeyBase64URL
        case relayURL
        case relayToken
        case deviceName
        case bleEnabled
        case relayEnabled
        case pauseWhenLocked
    }

    init(
        channelID: String,
        e2eeKeyBase64URL: String,
        relayURL: String,
        relayToken: String,
        deviceName: String,
        bleEnabled: Bool,
        relayEnabled: Bool,
        pauseWhenLocked: Bool
    ) {
        self.channelID = channelID
        self.e2eeKeyBase64URL = e2eeKeyBase64URL
        self.relayURL = relayURL
        self.relayToken = relayToken
        self.deviceName = deviceName
        self.bleEnabled = bleEnabled
        self.relayEnabled = relayEnabled
        self.pauseWhenLocked = pauseWhenLocked
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.channelID = try container.decode(String.self, forKey: .channelID)
        self.e2eeKeyBase64URL = try container.decode(String.self, forKey: .e2eeKeyBase64URL)
        self.relayURL = try container.decode(String.self, forKey: .relayURL)
        self.relayToken = try container.decode(String.self, forKey: .relayToken)
        self.deviceName = try container.decode(String.self, forKey: .deviceName)
        self.bleEnabled = try container.decode(Bool.self, forKey: .bleEnabled)
        self.relayEnabled = try container.decode(Bool.self, forKey: .relayEnabled)
        self.pauseWhenLocked = try container.decodeIfPresent(Bool.self, forKey: .pauseWhenLocked) ?? true
    }

    static func generateDefault() -> AppConfig {
        let hostName = Host.current().localizedName ?? ProcessInfo.processInfo.hostName
        return AppConfig(
            channelID: randomHex(byteCount: 16),
            e2eeKeyBase64URL: randomBytes(count: 32).base64URLEncodedString(),
            relayURL: "",
            relayToken: "",
            deviceName: hostName.isEmpty ? "Mac" : hostName,
            bleEnabled: true,
            relayEnabled: true,
            pauseWhenLocked: true
        )
    }

    mutating func regenerateCredentials() {
        channelID = randomHex(byteCount: 16)
        e2eeKeyBase64URL = randomBytes(count: 32).base64URLEncodedString()
    }

    var e2eeKeyData: Data? {
        Data(base64URLEncoded: e2eeKeyBase64URL)
    }

    var pairingURI: String {
        var components = URLComponents()
        components.scheme = "pcrelay"
        components.host = "v1"
        var items: [URLQueryItem] = [
            URLQueryItem(name: "channel", value: channelID),
            URLQueryItem(name: "key", value: e2eeKeyBase64URL),
        ]
        if !relayURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            items.append(URLQueryItem(name: "relay", value: relayURL.trimmingCharacters(in: .whitespacesAndNewlines)))
        }
        if !relayToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            items.append(URLQueryItem(name: "token", value: relayToken.trimmingCharacters(in: .whitespacesAndNewlines)))
        }
        components.queryItems = items
        return components.string ?? ""
    }

    mutating func applyPairingURI(_ raw: String) -> Bool {
        guard let components = URLComponents(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              components.scheme == "pcrelay",
              components.host == "v1",
              let items = components.queryItems
        else {
            return false
        }

        let map = Dictionary(items.compactMap { item in
            item.value.map { (item.name, $0) }
        }, uniquingKeysWith: { _, latest in latest })

        guard let channel = map["channel"], channel.count >= 16,
              let key = map["key"],
              let keyData = Data(base64URLEncoded: key), keyData.count == 32
        else {
            return false
        }

        self.channelID = channel
        self.e2eeKeyBase64URL = key
        self.relayURL = map["relay"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        self.relayToken = map["token"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return true
    }

    static func configFileURL() -> URL {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        return appSupport
            .appendingPathComponent("PCRelay", isDirectory: true)
            .appendingPathComponent("config.json")
    }

    static func loadOrCreate() -> AppConfig {
        let url = configFileURL()
        if let data = try? Data(contentsOf: url),
           let decoded = try? JSONDecoder().decode(AppConfig.self, from: data),
           decoded.e2eeKeyData?.count == 32 {
            return decoded
        }
        let fresh = generateDefault()
        fresh.save()
        return fresh
    }

    func save() {
        let url = Self.configFileURL()
        let dir = url.deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        if let data = try? encoder.encode(self) {
            try? data.write(to: url, options: .atomic)
        }
    }
}

private func randomBytes(count: Int) -> Data {
    var bytes = [UInt8](repeating: 0, count: count)
    _ = SecRandomCopyBytes(kSecRandomDefault, count, &bytes)
    return Data(bytes)
}

private func randomHex(byteCount: Int) -> String {
    randomBytes(count: byteCount).map { String(format: "%02x", $0) }.joined()
}

extension Data {
    func base64URLEncodedString() -> String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    init?(base64URLEncoded string: String) {
        var normalized = string
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let remainder = normalized.count % 4
        if remainder > 0 {
            normalized.append(String(repeating: "=", count: 4 - remainder))
        }
        self.init(base64Encoded: normalized)
    }
}
