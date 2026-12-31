package me.fengqi.pcrelay

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.ConcurrentLinkedDeque

/**
 * Coordinates one-tap transport mode switching (AUTO / BLE_ONLY / RELAY_ONLY)
 * over the unified AES-256-GCM envelope, with a brief retry buffer for transient BLE reconnects.
 */
class NotificationDispatcher(
    private val settingsStore: SettingsStore,
    val bleManager: BleTransportManager,
    private val relayTransport: RelayTransport = RelayTransport(),
) {
    private data class PendingBleItem(
        val envelope: ByteArray,
        val createdAtMs: Long,
    )

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val pendingBleQueue = ConcurrentLinkedDeque<PendingBleItem>()

    private val _lastDeliveryStatus = MutableStateFlow("尚无发送记录")
    val lastDeliveryStatus: StateFlow<String> = _lastDeliveryStatus

    init {
        bleManager.onPeerReady = {
            scope.launch { flushPendingBle() }
        }
    }

    fun syncRuntimeState() {
        val settings = settingsStore.load()
        val bleActive = settings.enabled && settings.transportMode != TransportMode.RELAY_ONLY
        bleManager.syncBoundDevices(settings.boundDevices, bleActive)
    }

    fun dispatch(payload: NotificationPayload) {
        scope.launch {
            dispatchSuspend(payload)
        }
    }

    suspend fun dispatchSuspend(payload: NotificationPayload): String {
        val settings = settingsStore.load()
        if (!settings.enabled) {
            return record("转发总开关已关闭")
        }

        val key = settings.e2eeKeyBytes()
            ?: return record("未导入有效配对密钥")

        val envelope = try {
            EnvelopeCrypto.encrypt(payload, key)
        } catch (e: Exception) {
            return record("加密失败: ${e.message}")
        }

        return when (settings.transportMode) {
            TransportMode.BLE_ONLY -> sendViaBle(envelope, queueOnMiss = true)
            TransportMode.RELAY_ONLY -> sendViaRelay(settings, payload.id, envelope)
            TransportMode.AUTO -> {
                if (bleManager.isAnyConnected()) {
                    val sent = bleManager.sendEnvelope(envelope)
                    if (sent > 0) {
                        return record("BLE 发送成功 ($sent 台设备)")
                    }
                }
                if (settings.relayUrl.isNotBlank()) {
                    val relayResult = relayTransport.push(settings, payload.id, envelope)
                    if (relayResult.ok) {
                        return record("自动回退 Relay 成功 (在线 ${relayResult.delivered} 台)")
                    }
                    enqueuePendingBle(envelope)
                    return record("BLE 未连接且 Relay 失败: ${relayResult.error}（已暂存待蓝牙补发）")
                }
                enqueuePendingBle(envelope)
                record("BLE 暂未连接，已缓存等待重连补发")
            }
        }
    }

    private suspend fun sendViaBle(envelope: ByteArray, queueOnMiss: Boolean): String {
        val sent = bleManager.sendEnvelope(envelope)
        if (sent > 0) {
            return record("BLE 发送成功 ($sent 台设备)")
        }
        if (queueOnMiss) {
            enqueuePendingBle(envelope)
            return record("BLE 暂未连接，已缓存等待重连补发")
        }
        return record("BLE 发送失败: 无已连接电脑")
    }

    private suspend fun sendViaRelay(settings: AppSettings, msgId: String, envelope: ByteArray): String {
        val res = relayTransport.push(settings, msgId, envelope)
        return if (res.ok) {
            record("Relay 推送成功 (在线 ${res.delivered} 台)")
        } else {
            record("Relay 推送失败: ${res.error}")
        }
    }

    private fun enqueuePendingBle(envelope: ByteArray) {
        val now = System.currentTimeMillis()
        pendingBleQueue.addLast(PendingBleItem(envelope, now))
        while (pendingBleQueue.size > 10) {
            pendingBleQueue.pollFirst()
        }
    }

    private suspend fun flushPendingBle() {
        val settings = settingsStore.load()
        if (!settings.enabled || settings.transportMode == TransportMode.RELAY_ONLY) {
            pendingBleQueue.clear()
            return
        }
        val now = System.currentTimeMillis()
        var resent = 0
        while (true) {
            val item = pendingBleQueue.pollFirst() ?: break
            if (now - item.createdAtMs > 15_000L) continue
            val sent = bleManager.sendEnvelope(item.envelope)
            if (sent > 0) {
                resent++
            } else {
                pendingBleQueue.addFirst(item)
                break
            }
        }
        if (resent > 0) {
            record("BLE 重连后补发成功 ($resent 条)")
        }
    }

    private fun record(message: String): String {
        val time = SimpleDateFormat("HH:mm:ss", Locale.getDefault()).format(Date())
        val line = "[$time] $message"
        _lastDeliveryStatus.value = line
        return line
    }
}
