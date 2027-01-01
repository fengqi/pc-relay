import Foundation

private struct RelayEventPayload: Decodable {
    let id: String
    let envelope: String
}

final class RelayClient: @unchecked Sendable {
    private let lock = NSLock()
    private var task: Task<Void, Never>?
    private var activeConfig: AppConfig?

    private let onEnvelope: @Sendable (Data) -> Void
    private let onStatusChange: @Sendable (String) -> Void

    init(
        onEnvelope: @escaping @Sendable (Data) -> Void,
        onStatusChange: @escaping @Sendable (String) -> Void
    ) {
        self.onEnvelope = onEnvelope
        self.onStatusChange = onStatusChange
    }

    func start(config: AppConfig) {
        lock.lock()
        task?.cancel()
        activeConfig = config
        lock.unlock()

        let base = config.relayURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard config.relayEnabled else {
            onStatusChange("已关闭")
            return
        }
        guard !base.isEmpty else {
            onStatusChange("未配置地址")
            return
        }

        let newTask = Task<Void, Never> { [weak self] in
            guard let self else { return }
            await self.runLoop(config: config)
        }
        lock.lock()
        task = newTask
        lock.unlock()
    }

    func stop() {
        lock.lock()
        task?.cancel()
        task = nil
        activeConfig = nil
        lock.unlock()
        onStatusChange("已关闭")
    }

    func reconnectIfRunning() {
        lock.lock()
        let cfg = activeConfig
        lock.unlock()
        if let cfg, cfg.relayEnabled {
            start(config: cfg)
        }
    }

    private func runLoop(config: AppConfig) async {
        let sessionConfig = URLSessionConfiguration.ephemeral
        sessionConfig.urlCache = nil
        sessionConfig.requestCachePolicy = .reloadIgnoringLocalCacheData
        sessionConfig.httpCookieStorage = nil
        sessionConfig.httpShouldSetCookies = false
        sessionConfig.timeoutIntervalForRequest = 60
        sessionConfig.timeoutIntervalForResource = .greatestFiniteMagnitude
        let session = URLSession(configuration: sessionConfig)
        defer { session.invalidateAndCancel() }

        var backoffSeconds: UInt64 = 1

        while !Task.isCancelled {
            guard let streamURL = buildStreamURL(config: config) else {
                onStatusChange("地址无效")
                return
            }

            var request = URLRequest(url: streamURL)
            request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
            let token = config.relayToken.trimmingCharacters(in: .whitespacesAndNewlines)
            if !token.isEmpty {
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }

            onStatusChange("连接中...")
            do {
                let (bytes, response) = try await session.bytes(for: request)
                guard let http = response as? HTTPURLResponse else {
                    throw URLError(.badServerResponse)
                }
                guard http.statusCode == 200 else {
                    onStatusChange("HTTP \(http.statusCode)")
                    try await Task.sleep(nanoseconds: backoffSeconds * 1_000_000_000)
                    backoffSeconds = min(backoffSeconds * 2, 15)
                    continue
                }

                backoffSeconds = 1
                onStatusChange("已连接")

                for try await line in bytes.lines {
                    if Task.isCancelled { break }
                    guard line.hasPrefix("data:") else { continue }
                    let jsonText = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
                    guard let jsonData = jsonText.data(using: .utf8),
                          let event = try? JSONDecoder().decode(RelayEventPayload.self, from: jsonData),
                          let envelope = Data(base64Encoded: event.envelope)
                    else {
                        continue
                    }
                    onEnvelope(envelope)
                }
            } catch is CancellationError {
                return
            } catch {
                if Task.isCancelled { return }
                onStatusChange("断开重连中 (\(backoffSeconds)s)")
                try? await Task.sleep(nanoseconds: backoffSeconds * 1_000_000_000)
                backoffSeconds = min(backoffSeconds * 2, 15)
            }
        }
    }

    private func buildStreamURL(config: AppConfig) -> URL? {
        let trimmed = config.relayURL.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        var components = URLComponents(string: "\(trimmed)/v1/channels/\(config.channelID)/stream")
        components?.queryItems = [URLQueryItem(name: "device", value: config.deviceName)]
        return components?.url
    }
}
