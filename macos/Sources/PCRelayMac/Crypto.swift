import CryptoKit
import Foundation

struct NotificationPayload: Codable, Sendable {
    let v: Int
    let id: String
    let ts: Int64
    let pkg: String
    let app: String
    let title: String
    let text: String
    let subText: String?
    let device: String?

    enum CodingKeys: String, CodingKey {
        case v, id, ts, pkg, app, title, text, device
        case subText = "sub_text"
    }
}

enum EnvelopeCrypto {
    static let version: UInt8 = 0x01
    static let nonceLength = 12
    static let tagLength = 16
    static let minLength = 1 + nonceLength + tagLength

    /// Decrypts `[version(1) || nonce(12) || ciphertext || tag(16)]` using AES-256-GCM.
    static func decrypt(envelope: Data, keyData: Data) throws -> NotificationPayload {
        guard envelope.count >= minLength,
              envelope[envelope.startIndex] == version,
              keyData.count == 32
        else {
            throw CryptoError.invalidEnvelope
        }

        let combined = envelope.dropFirst(1)
        let sealedBox = try AES.GCM.SealedBox(combined: combined)
        let symmetricKey = SymmetricKey(data: keyData)
        let plaintext = try AES.GCM.open(sealedBox, using: symmetricKey)
        return try JSONDecoder().decode(NotificationPayload.self, from: plaintext)
    }

    enum CryptoError: Error {
        case invalidEnvelope
    }
}

/// Thread-safe bounded ring deduplicator to avoid duplicate popups across BLE and Relay.
final class NotificationDeduplicator: @unchecked Sendable {
    private let lock = NSLock()
    private let capacity: Int
    private var order: [String] = []
    private var seen: Set<String> = []

    init(capacity: Int = 256) {
        self.capacity = capacity
    }

    /// Returns true if this ID has not been seen recently and records it.
    func shouldAccept(id: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }

        if seen.contains(id) {
            return false
        }
        seen.insert(id)
        order.append(id)
        if order.count > capacity {
            let evicted = order.removeFirst()
            seen.remove(evicted)
        }
        return true
    }
}
