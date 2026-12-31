import Foundation
import UserNotifications

final class DesktopNotifier: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    private let hasBundleIdentifier: Bool

    override init() {
        self.hasBundleIdentifier = Bundle.main.bundleIdentifier != nil
        super.init()
        if hasBundleIdentifier {
            let center = UNUserNotificationCenter.current()
            center.delegate = self
            center.requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in }
        }
    }

    func present(appName: String, title: String, body: String, source: String) {
        let trimmedApp = appName.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let displayTitle: String
        if trimmedApp.isEmpty {
            displayTitle = trimmedTitle
        } else if trimmedTitle.isEmpty || trimmedTitle.caseInsensitiveCompare(trimmedApp) == .orderedSame {
            displayTitle = trimmedApp
        } else {
            displayTitle = "\(trimmedApp) · \(trimmedTitle)"
        }
        let displayBody = body.isEmpty ? "(空通知)" : body

        if hasBundleIdentifier {
            let content = UNMutableNotificationContent()
            content.title = displayTitle
            content.subtitle = "来自手机 (\(source))"
            content.body = displayBody
            content.sound = .default

            let request = UNNotificationRequest(
                identifier: UUID().uuidString,
                content: content,
                trigger: nil
            )
            UNUserNotificationCenter.current().add(request)
        } else {
            presentWithAppleScript(title: displayTitle, subtitle: "来自手机 (\(source))", body: displayBody)
        }
    }

    // Ensure banners are shown even when the menu bar app is active.
    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        completionHandler([.banner, .sound])
    }

    private func presentWithAppleScript(title: String, subtitle: String, body: String) {
        let escapedTitle = escapeAppleScript(title)
        let escapedSub = escapeAppleScript(subtitle)
        let escapedBody = escapeAppleScript(body)
        let script = "display notification \"\(escapedBody)\" with title \"\(escapedTitle)\" subtitle \"\(escapedSub)\""
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        process.arguments = ["-e", script]
        try? process.run()
    }

    private func escapeAppleScript(_ text: String) -> String {
        text
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
            .replacingOccurrences(of: "\n", with: " ")
    }
}
