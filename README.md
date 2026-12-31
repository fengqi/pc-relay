# PC Relay

English | [简体中文](README.zh-CN.md)

Dual-transport notification forwarder from **Android → Desktop (macOS & Windows)**. Supports both **End-to-End Encrypted Relay (HTTPS + SSE)** and **Bluetooth Low Energy (BLE GATT auto-reconnect)** simultaneously, with one-tap mode switching on Android (**Auto (BLE first) / BLE Only / Relay Only**).

See [docs/protocol.md](docs/protocol.md) for the wire protocol and [docs/guide.md](docs/guide.md) for architecture FAQ, multi-PC usage, troubleshooting, and Android release signing.

---

## Project Structure

```text
pc-relay/
├── assets/icons/        # Source SVGs for the Relay Arc icon system
├── docs/                # Protocol spec (protocol.md) and usage/troubleshooting guide (guide.md)
├── relay/               # Go Relay server (standard library only, zero external dependencies)
├── macos/               # macOS Swift menu bar app (CoreBluetooth + URLSession SSE + UserNotifications)
├── windows/             # Windows Rust tray app (Win32 + WinRT GattServiceProvider + WinHTTP SSE + CNG)
└── android/             # Android Kotlin app (NotificationListenerService + BLE Central + Relay POST + QR scan)
```

---

## Release Targets (GitHub Actions)

Pushing a 3-segment semver tag (`vX.Y.Z`, e.g. `v0.1.0`) triggers [.github/workflows/release.yml](.github/workflows/release.yml) to build and publish:

| Component | Target Architecture | Artifact |
| :--- | :--- | :--- |
| Relay Server (Go) | Linux `x86_64` (`amd64`) | `pc-relay-server-linux-amd64.tar.gz` |
| Windows Client (Rust) | Windows `x86_64` (`win-x64`) | `PCRelayWindows-win-x64-setup.exe`, `PCRelayWindows-win-x64.zip` |
| macOS Client (Swift) | macOS Apple Silicon (`arm64`) | `PCRelayMac-macos-arm64.dmg`, `PCRelayMac-macos-arm64.zip` |
| Android Client (Kotlin) | Android `arm64-v8a` | `pc-relay-android-arm64.apk` |

Required GitHub Actions Secrets for Android Release signing: `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`.

---

## Quick Start

### 1. Deploy Go Relay (for Relay mode or Auto fallback)

```bash
cd relay
go build -o pc-relay .
./pc-relay -addr :8080 -auth-token "your-strong-secret"
```

Or via environment variables:

```bash
PC_RELAY_ADDR=:8080 PC_RELAY_AUTH_TOKEN="your-strong-secret" ./pc-relay
```

Put an HTTPS reverse proxy (Nginx / Caddy / Cloudflare Tunnel) in front in production. The server sets `X-Accel-Buffering: no` automatically to prevent SSE buffering.

---

### 2. Run macOS Menu Bar Client (arm64)

Build the signed `.app` bundle (recommended so macOS `UNUserNotificationCenter`, custom `AppIcon`, and Bluetooth permissions work cleanly), or package a drag-to-Applications `.dmg`:

```bash
cd macos
./scripts/build_app.sh
open build/PCRelayMac.app

# Optional: build drag-to-Applications DMG (outputs build/PCRelayMac-macos-arm64.dmg)
./scripts/build_dmg.sh
```

> During local development, `swift run` also works and falls back to `osascript` for notifications when launched outside a `.app` bundle.

On first launch, a random `channel` and 32-byte AES-256 key are generated in `~/Library/Application Support/PCRelay/config.json`:
1. Click the menu bar icon → **Configure Relay URL & Token** (leave empty for BLE-only).
2. Click **Show Pairing QR Code** to scan directly from Android, or **Copy Pairing Code (`pcrelay://...`)** to share with another computer.

---

### 3. Run Windows Tray Client (x86_64)

Download `PCRelayWindows-win-x64-setup.exe` (per-user installer into `%LOCALAPPDATA%\Programs\PCRelay`, no UAC required, optional autostart) or `PCRelayWindows-win-x64.zip` (portable single native `.exe`, zero runtime dependencies) from Releases, or build from source on Windows 10/11 with Rust MSVC toolchain:

```powershell
cd windows
cargo build --release
.\target\release\PCRelayWindows.exe

# Optional: build Inno Setup installer locally (requires Inno Setup 6)
.\scripts\build_setup.ps1
```

- Configuration is stored at `%APPDATA%\PCRelay\config.json`.
- To receive notifications on both Mac and Windows, generate credentials on one computer and import the same `pcrelay://...` URI on the other.
- **Bluetooth Sleep Tip**: If BLE advertising stops after sleep/wake, open **Device Manager → Bluetooth → Adapter Properties → Power Management** and uncheck *"Allow the computer to turn off this device to save power"*.

---

### 4. Build & Configure Android Client (arm64)

Build with the bundled Gradle Wrapper (or open `android/` in Android Studio):

```bash
cd android
ANDROID_HOME="$HOME/Library/Android/sdk" ./gradlew :app:assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

After installation:
1. Tap **Notification Permission** and enable **PC Relay**.
2. Tap **Bluetooth Permission** and **Battery Optimization** (recommended to prevent Doze from throttling background delivery).
3. Tap **Scan Pairing QR Code** to scan the QR code shown on macOS/Windows (or paste `pcrelay://v1?...` manually).
4. For BLE transport: tap **Scan Bluetooth PC** and pick your running desktop to bind and pair (Bonding exchanges IRK so desktop RPA MAC rotation does not break `autoConnect`).
5. Use the top segmented control to switch between **Auto / BLE Only / Relay Only** and tap **Send Test Notification** to verify.

---

## Security

- Every notification is encrypted on Android with **AES-256-GCM** using a unique random 12-byte nonce before leaving the phone; the Relay server never sees plaintext.
- Both BLE and Relay carry the exact same ciphertext envelope and message `id`; desktop clients deduplicate the last 256 IDs so switching transports never causes duplicate alerts.

---

## License

This project is licensed under the **GNU General Public License v3.0 (GPL-3.0)** — see [LICENSE](LICENSE) for details.
