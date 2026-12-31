# PC Relay

[English](README.md) | 简体中文

Android 手机 → 电脑（macOS / Windows）双通道通知转发工具。同时支持 **方案 A（端到端加密 Relay 中转）** 与 **方案 B（低功耗蓝牙 BLE GATT 自动回连）**，手机端可一键切换 **自动（BLE 优先）/ 仅蓝牙 / 仅中转**。

协议规范见 [docs/protocol.md](docs/protocol.md)，架构背景、多电脑协同规则、各端排障与 Release 签名步骤见 [docs/guide.md](docs/guide.md)。

---

## 项目结构

```text
pc-relay/
├── assets/icons/        # Stitch 设计的 Relay Arc 全套源 SVG 图标
├── docs/                # 通信协议规范（protocol.md）与使用排障手册（guide.md）
├── relay/               # Go 中转服务端（纯标准库，零外部依赖）
├── macos/               # macOS Swift 菜单栏客户端（CoreBluetooth + URLSession SSE + UserNotifications）
├── windows/             # Windows Rust 托盘客户端（Win32 + WinRT GattServiceProvider + WinHTTP SSE + CNG）
└── android/             # Android Kotlin 客户端（NotificationListenerService + BLE Central + Relay POST + 扫码配对）
```

---

## 自动构建与发布产物

推送三段式语义化 Tag（`vX.Y.Z`，如 `v0.1.0`）会自动触发 [.github/workflows/release.yml](.github/workflows/release.yml) 构建并发布 GitHub Release：

| 组件 | 目标架构 | 产物 |
| :--- | :--- | :--- |
| Relay 服务端 (Go) | Linux `x86_64` (`amd64`) | `pc-relay-server-linux-amd64.tar.gz` |
| Windows 客户端 (Rust) | Windows `x86_64` (`win-x64`) | `PCRelayWindows-win-x64-setup.exe`、`PCRelayWindows-win-x64.zip` |
| macOS 客户端 (Swift) | macOS Apple Silicon (`arm64`) | `PCRelayMac-macos-arm64.dmg`、`PCRelayMac-macos-arm64.zip` |
| Android 客户端 (Kotlin) | Android `arm64-v8a` | `pc-relay-android-arm64.apk` |

Android 正式发布构建需在仓库 Actions Secrets 中配置：`ANDROID_KEYSTORE_BASE64`、`ANDROID_KEYSTORE_PASSWORD`、`ANDROID_KEY_ALIAS`、`ANDROID_KEY_PASSWORD`。

---

## 快速上手

### 1. 部署 Go Relay（使用方案 A 或自动回退时）

```bash
cd relay
go build -o pc-relay .
./pc-relay -addr :8080 -auth-token "your-strong-secret"
```

环境变量方式：

```bash
PC_RELAY_ADDR=:8080 PC_RELAY_AUTH_TOKEN="your-strong-secret" ./pc-relay
```

生产环境建议前面挂一层 HTTPS 反向代理（Nginx / Caddy / Cloudflare Tunnel）；服务已输出 `X-Accel-Buffering: no` 防止代理缓冲 SSE 流。

---

### 2. 运行 macOS 菜单栏客户端（arm64）

直接打包 `.app`（推荐，可正常触发 `UNUserNotificationCenter` 系统通知、应用图标与蓝牙权限弹窗），或打包带「拖入应用程序」指引界面的 `.dmg` 镜像：

```bash
cd macos
./scripts/build_app.sh
open build/PCRelayMac.app

# 可选：生成拖拽安装 DMG（输出 build/PCRelayMac-macos-arm64.dmg）
./scripts/build_dmg.sh
```

> 若仅开发调试，也可运行 `swift run`（未打包 `.app` 时会自动回退到 `osascript` 弹通知）。

首次运行会在 `~/Library/Application Support/PCRelay/config.json` 自动生成随机 `channel` 和 32 字节 AES-256 密钥：
1. 点击菜单栏图标 → **配置 Relay 地址与令牌...**（仅用蓝牙可留空）。
2. 点击 **显示配对二维码...** 供手机直接扫码，或点击 **复制配对码 (`pcrelay://...`)** 导入到另一台电脑。

---

### 3. 运行 Windows 托盘客户端（x86_64）

直接下载 GitHub Release 中的 `PCRelayWindows-win-x64-setup.exe`（安装版，默认装到 `%LOCALAPPDATA%\Programs\PCRelay`，免管理员权限，支持勾选开机自启）或 `PCRelayWindows-win-x64.zip`（原生单文件免安装版，零运行时依赖），也可以在 Windows 10/11 安装 Rust MSVC 工具链后从源码编译：

```powershell
cd windows
cargo build --release
.\target\release\PCRelayWindows.exe

# 可选：本地打包 Inno Setup 安装程序（需安装 Inno Setup 6）
.\scripts\build_setup.ps1
```

- 配置文件保存于 `%APPDATA%\PCRelay\config.json`。
- 如果同时使用 Mac 和 Windows，可在其中一台电脑生成配对码，在另一台电脑托盘菜单点击 **导入配对码...**，即可共用同一密钥与 Relay 通道。
- **蓝牙防休眠建议**：若电脑休眠唤醒后 BLE 异常，在「设备管理器 → 蓝牙 → 蓝牙适配器属性 → 电源管理」取消勾选「允许计算机关闭此设备以节约电源」。

---

### 4. 构建并配置 Android 客户端（arm64）

直接使用项目内置的 Gradle Wrapper 编译（或用 Android Studio 打开 `android/` 目录）：

```bash
cd android
ANDROID_HOME="$HOME/Library/Android/sdk" ./gradlew :app:assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

安装完成后按界面引导配置：
1. 点击首页 **通知权限**，开启「PC Relay 通知转发」的通知使用权。
2. 点击 **蓝牙权限** 与 **后台保活**（建议加入省电白名单，避免 Doze 杀掉通知转发）。
3. 点击 **扫码导入配对码** 直接扫描 Mac / Windows 端弹出的配对二维码（或点击 **粘贴配对码** 手动导入 `pcrelay://v1?...`）。
4. 如需使用 BLE：点击 **扫描蓝牙电脑**，选中正在运行的电脑即可完成绑定并触发系统蓝牙配对（用于交换 IRK，避免桌面端 BLE 随机地址轮换导致 `autoConnect` 失效）。
5. 顶部一键切换 **自动 / 仅蓝牙 / 仅中转**，点击底部 **发送测试通知到电脑** 即可验证链路。

---

## 安全说明

- 所有通知在 Android 端以 **AES-256-GCM**（独立随机 12 字节 Nonce）加密后发送，Relay 服务端无法解密通知正文。
- BLE 与 Relay 使用同一套密文格式与消息 `id` 去重逻辑（桌面端缓存最近 256 条 ID），避免切换通道或重传造成重复弹窗。

---

## 开源协议

本项目基于 **GNU General Public License v3.0 (GPL-3.0)** 开源，详见 [LICENSE](LICENSE)。
