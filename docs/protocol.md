# PC Relay 统一协议规范 (v1)

本协议同时服务于 **Relay（HTTPS + SSE）** 与 **BLE GATT** 两种传输通道。两种通道传输完全相同的端到端加密信封（Envelope），桌面端解密后统一按 `id` 去重并弹出系统原生通知。

---

## 1. 配对配置格式 (`pcrelay://`)

桌面端（macOS / Windows）可生成一套配对凭据并导出为配对 URI，供 Android 端及其他电脑端导入（多台电脑导入同一配对串即可同时接收通知）：

```text
pcrelay://v1?channel=<channel_id>&key=<base64url_e2ee_key>&relay=<url_encoded_relay_url>&token=<url_encoded_relay_token>
```

字段说明：
- `channel`：32 位十六进制随机字符串（128-bit 熵），用作 Relay 房间标识。
- `key`：32 字节（256-bit）随机密钥的 Base64URL（无 padding）编码，仅用于 Android 与桌面端本地 AES-256-GCM 加解密，**绝不发送给 Relay**。
- `relay`：Relay 服务基础地址，如 `https://relay.example.com` 或 `http://127.0.0.1:8080`（可选，仅用蓝牙时可为空）。
- `token`：Relay 访问令牌（可选，对应服务端 `-auth-token` / `PC_RELAY_AUTH_TOKEN`）。

导入配对 URI 时，以新 URI 为准完整覆盖本地的 `channel`、`key`、`relay` 与 `token`（未携带 `relay` 或 `token` 时对应清空）。

---

## 2. 通知明文 Payload (JSON, UTF-8)

加密前的通知对象：

```json
{
  "v": 1,
  "id": "550e8400-e29b-41d4-a716-446655440000",
  "ts": 1735614000123,
  "pkg": "com.tencent.mm",
  "app": "微信",
  "title": "张三",
  "text": "下午两点开会",
  "sub_text": "",
  "device": "Pixel 9"
}
```

字段说明：
- `v`：协议版本，固定为 `1`。
- `id`：UUIDv4，桌面端用于去重（缓存最近 256 条，避免重传或切换通道时重复弹窗）。
- `ts`：通知生成时间戳（Unix 毫秒）。
- `pkg`：Android 应用包名。
- `app`：Android 应用展示名。
- `title`：通知标题。
- `text`：通知正文（优先取 `EXTRA_BIG_TEXT`，回退 `EXTRA_TEXT`）。
- `sub_text`：副标题 / 摘要（可为空）。
- `device`：发送端手机名称（`Build.MODEL`）。

---

## 3. 端到端加密信封 (Binary Envelope)

算法：**AES-256-GCM**，无 AAD，每条消息生成独立随机 12 字节 Nonce。

二进制布局：

```text
+---------------+--------------------+------------------------+-------------------+
| Version (1 B) | Nonce / IV (12 B)  | Ciphertext (N B)       | GCM Tag (16 B)    |
+---------------+--------------------+------------------------+-------------------+
      0x01           random bytes        AES-256-GCM output         128-bit tag
```

- 最小合法长度：`1 + 12 + 16 = 29` 字节。
- 版本字节不为 `0x01` 或 GCM 认证失败时，接收端静默丢弃。

---

## 4. 通道 A：Relay HTTP / SSE 协议

### 鉴权
如果服务端配置了 `PC_RELAY_AUTH_TOKEN`，所有 `/v1/...` 请求必须携带：
```http
Authorization: Bearer <token>
```

### 4.1 手机端推送通知
- **请求**：`POST /v1/channels/{channelId}/push`
- **Content-Type**：`application/json`
- **Body**：
  ```json
  {
    "id": "550e8400-e29b-41d4-a716-446655440000",
    "envelope": "<standard-base64-encoded-binary-envelope>"
  }
  ```
- **大小限制**：Body 不超过 `32 KiB`。
- **响应**：`200 OK`
  ```json
  {
    "ok": true,
    "delivered": 1
  }
  ```
  `delivered` 表示当前在线并成功投递的桌面端连接数。

### 4.2 桌面端订阅推送 (SSE)
- **请求**：`GET /v1/channels/{channelId}/stream?device=<device_name>`
- **Accept**：`text/event-stream`
- **服务端事件**：
  - 建立连接后立即发送一条注释行 `: connected\n\n`。
  - 每 25 秒发送心跳注释 `: ping\n\n`，防止代理/NAT 断连。
  - 收到推送时广播：
    ```text
    event: notification
    data: {"id":"...","envelope":"..."}

    ```

### 4.3 健康检查
- `GET /healthz` → `200 OK` (`{"ok":true}`)

---

## 5. 通道 B：BLE GATT 协议

### 角色分配
- **桌面端（macOS / Windows）**：BLE Peripheral（GATT Server），持续广播自定义 Service UUID。
- **Android 端**：BLE Central，通过 `connectGatt(context, true, callback, TRANSPORT_LE)` 交由蓝牙芯片底层自动回连。

### GATT UUID 定义
- **Service UUID**：`7C5A0001-9E4B-4F3A-B2D1-8E6F1A2B3C4D`
- **Write Characteristic UUID**：`7C5A0002-9E4B-4F3A-B2D1-8E6F1A2B3C4D`
  - 属性：`Write` + `WriteWithoutResponse`（建议优先使用 `Write` 以获得链路层确认）。
- **Status / Keepalive Characteristic UUID**：`7C5A0003-9E4B-4F3A-B2D1-8E6F1A2B3C4D`
  - 属性：`Read` + `Notify`（含标准 CCCD `00002902-0000-1000-8000-00805F9B34FB`）。
  - 作用：`Read` 返回桌面端名称 UTF-8；Android 连接并发现服务后应立即订阅 `Notify`（写入 CCCD `ENABLE_NOTIFICATION_VALUE`），用于维持 BLE 长连接不被 macOS `bluetoothd` 空闲断开，并让桌面端实时感知已连接的手机数量。

### 分包帧格式（写入 `7C5A0002`）
单次 BLE ATT 写入受限于 `MTU - 3`（默认 20 字节，协商后通常 182–514 字节）。每个分包前附加 4 字节帧头：

```text
+--------------------+-------------------+-------------------+------------------------+
| msg_seq (2 B, BE)  | chunk_idx (1 B)   | chunk_cnt (1 B)   | chunk_payload (1..M B) |
+--------------------+-------------------+-------------------+------------------------+
```

- `msg_seq`：无符号 16 位大端递增序列号（发送端每条加密信封递增 1）。
- `chunk_idx`：当前分片索引（`0` 到 `chunk_cnt - 1`）。
- `chunk_cnt`：总分片数（`1` 到 `255`）。
- `chunk_payload`：当前分片的密文字节片段。

重组规则：
1. 桌面端按 `(peer_id, msg_seq)` 缓存收到的分片；超过 10 秒未收齐的半包自动清理。
2. 收齐 `0 .. chunk_cnt - 1` 后按序拼接为完整 Binary Envelope，送入与 Relay 相同的 AES-256-GCM 解密器与去重器。
3. 为了保证 macOS/Windows 随机 MAC（RPA）轮换后 `autoConnect=true` 依然有效，Android 端首次绑定桌面端时建议触发系统蓝牙配对（Bonding）以交换 IRK。
