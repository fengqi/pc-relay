# PC Relay 使用指南与排障手册

本文档记录项目的设计背景、多电脑协同规则、各平台常见坑与正式发布签名配置。协议细节见 [protocol.md](protocol.md)。

---

## 1. 架构背景（为什么同时做 BLE + E2EE Relay）

- **为什么系统设置里手动配对蓝牙，离开后再回来不会自动重连？**
  单纯蓝牙配对只交换密钥，没有持续占住通道的业务 Profile（如音频 A2DP、键鼠 HID），系统几秒后就会主动断开链路。PC Relay 通过**桌面端常驻 BLE GATT Server 持续广播 + Android 端 `connectGatt(ctx, autoConnect = true)`** 把自动回连交给手机蓝牙芯片底层处理，实现类似智能手表的无感重连。
- **为什么不走局域网 mDNS 自动发现？**
  公司办公网常见有线/无线分属不同 VLAN 或开启 AP 隔离，UDP/mDNS 广播无法跨网段到达；而 BLE 点对点与 443 端口 HTTPS/SSE 中转都不受多网段限制。
- **为什么不默认依赖 Tailscale / WireGuard 组网？**
  Android 系统同一时间只允许存在一个活跃的 `VpnService`，常驻组网 VPN 会与常见代理工具冲突，且部分公司网络会拦截 UDP 流量。

---

## 2. 多电脑协同与模式路由规则

### 同一部手机同时连 Mac 和 Windows
**不需要在第二台电脑重新生成密钥，也不用手机重新扫码覆盖：**
1. 在第一台已配好的电脑（如 Mac）菜单里点 **复制配对码 (`pcrelay://...`)**。
2. 在第二台电脑（如 Windows）托盘菜单点 **导入配对码...**，粘贴同一串 URI（两台电脑即共享同一套 E2EE 密钥与 Relay 通道）。
3. 如需蓝牙直连，在手机上再点一次 **扫描蓝牙电脑**，把第二台电脑也加入绑定列表（Android 端支持同时维持多个 BLE 自动回连会话）。

### 三种模式的精确投递行为
- **自动（BLE 优先）**：
  - 只要有**任意一台**已绑定的 BLE 电脑处于连接状态，就**仅通过 BLE** 发送给当前已连接的蓝牙电脑，**不会再发给 Relay**。
  - 只有当所有已绑定的 BLE 电脑都未连接（或 BLE 写入全部失败）时，才回退到 Relay 广播给该通道所有在线桌面端。
  - **注意**：如果同时开着 Mac（已连 BLE）和 Windows（只连 Relay），`自动` 模式下只有 Mac 会收到；想两台同时收到，请把两台都绑定 BLE，或在手机首页一键切换为 **仅中转**。
- **仅蓝牙**：只发给当前已连接的 BLE 电脑，绝不走公网。
- **仅中转**：直接走 HTTPS POST 发到 Relay，广播给该 `channel` 下所有在线的 macOS / Windows 客户端。

---

## 3. Windows 端部署与排障

### 环境要求
- 系统要求：**Windows 10 2004（Build 19041）及以上 / Windows 11**（依赖 WinRT `GattServiceProvider`）。
- 直接下载 GitHub Release 的 `PCRelayWindows-win-x64-setup.exe`（默认安装到 `%LOCALAPPDATA%\Programs\PCRelay`，免管理员权限，支持勾选开机自启）或 `PCRelayWindows-win-x64.zip`（原生 Rust 单文件 `.exe`，使用系统 WinHTTP 与 CNG，**无需任何运行时**）。
- 从源码编译运行需安装 **Rust MSVC 工具链**（`cargo build --release`）。

### 常见问题
1. **启动后找不到图标**：Windows 10/11 默认会把新程序的托盘图标折叠到任务栏右下角 `^` 溢出菜单中，可手动拖到任务栏常驻。
2. **手机显示推送成功，但电脑不弹横幅**：检查 Windows 是否开启了**专注助手 / 勿扰模式**；开启时托盘通知横幅（`Shell_NotifyIconW`）会被静默收进右下角通知中心，不会弹出横幅。
3. **托盘提示「当前蓝牙硬件不支持 BLE 外设模式」**：部分旧蓝牙网卡或驱动不支持 `BluetoothAdapter.IsPeripheralRoleSupported`（BLE Peripheral 角色）。此时关闭 Windows 端 BLE 开关、使用 Relay 通道即可。
4. **电脑休眠唤醒后 BLE 断连不恢复**：打开「设备管理器 → 蓝牙 → 蓝牙适配器属性 → 电源管理」，取消勾选「允许计算机关闭此设备以节约电源」。

---

## 4. macOS 端排障

### 通知横幅左侧仍显示默认空白网格图标
如果之前先运行过无图标旧版 `PCRelayMac.app`，macOS 的 `iconservicesagent` 会按 Bundle ID 将空白图标缓存在用户缓存目录与进程内存中，仅重启 App 或执行 `lsregister` 可能不会刷新。按下面步骤清理即可恢复：

```bash
rm -rf "$(getconf DARWIN_USER_CACHE_DIR)com.apple.iconservices"/*
launchctl kickstart -k "gui/$(id -u)/com.apple.iconservices.iconservicesagent"
killall NotificationCenter usernoted
```

### 打包与开发运行区别
- 正式使用请运行 `./macos/scripts/build_app.sh` 生成带 `Assets.car`、`AppIcon.icns`、`Info.plist` 和 ad-hoc 签名的 `PCRelayMac.app`，`UNUserNotificationCenter`、应用图标与蓝牙权限才会正常工作。
- 裸跑 `swift run` 仅适合开发调试，此时没有 Bundle ID，通知会自动回退为 `osascript`。

---

## 5. Android 端构建、BLE 绑定与正式发布签名

### 构建工具版本
- 本工程锁定 **AGP 8.9.1 + Gradle Wrapper 8.14.9**，不兼容 Gradle 9。
- 命令行构建请始终使用项目自带的 `./gradlew`（不要调用本机全局 `gradle`）：
  ```bash
  cd android
  ANDROID_HOME="$HOME/Library/Android/sdk" ./gradlew :app:assembleDebug
  ```

### BLE 首次绑定与系统配对
- 绑定电脑时如果系统弹出蓝牙配对确认框，请务必点击**配对（Bonding）**。macOS 与 Windows 的 BLE MAC 地址会定期随机轮换（RPA），只有完成配对交换 IRK，Android 底层的 `autoConnect = true` 才能在离开工位又回来后自动找回电脑。

### GitHub Actions Release 签名配置
正式发布的 APK 必须用固定 Keystore 签名，否则每次 CI 生成的临时 `debug.keystore` 不同，升级版本时无法覆盖安装。

1. 在仓库目录外生成一套本项目专用的 Release Keystore（**切勿提交到 Git，务必将 `.jks` 与密码备份到密码管理器**）：
   ```bash
   mkdir -p ~/.android-keystores

   keytool -genkeypair -v \
     -keystore ~/.android-keystores/pc-relay-release.jks \
     -keyalg RSA -keysize 2048 -validity 10000 \
     -alias pcrelay \
     -dname "CN=fengqi, OU=PC Relay, O=fengqi, L=Beijing, ST=Beijing, C=CN"
   ```
2. 将 4 个 Secret 写入仓库：
   ```bash
   base64 -i ~/.android-keystores/pc-relay-release.jks | tr -d '\n' | gh secret set ANDROID_KEYSTORE_BASE64
   gh secret set ANDROID_KEY_ALIAS -b "pcrelay"
   gh secret set ANDROID_KEYSTORE_PASSWORD
   gh secret set ANDROID_KEY_PASSWORD
   ```
3. 推送三段式 Tag（如 `git tag v0.1.0 && git push origin v0.1.0`）触发自动发布。
4. **首次切换提醒**：如果手机上之前装的是本地 `assembleDebug` 调试包，第一次改用 CI 正式签名 Release 包时需先卸载调试包，之后所有 Release 版本均可直接覆盖升级。
