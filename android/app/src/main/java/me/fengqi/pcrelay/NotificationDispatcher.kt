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

/**
 * Coordinates one-tap transport mode switching (AUTO / BLE_ONLY / RELAY_ONLY)
 * over the unified AES-256-GCM envelope.
 */
class NotificationDispatcher(
    private val settingsStore: SettingsStore,
    val bleManager: BleTransportManager,
    private val relayTransport: RelayTransport = RelayTransport(),
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _lastDeliveryStatus = MutableStateFlow("尚无发送记录")
    val lastDeliveryStatus: StateFlow<String> = _lastDeliveryStatus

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
            TransportMode.BLE_ONLY -> sendViaBle(envelope)
            TransportMode.RELAY_ONLY -> sendViaRelay(settings, payload.id, envelope)
            TransportMode.AUTO -> {
                if (bleManager.isAnyConnected()) {
                    val sent = bleManager.sendEnvelope(envelope)
                    if (sent > 0) {
                        return record("BLE 发送成功 ($sent 台设备)")
                    }
                }
                val relayResult = relayTransport.push(settings, payload.id, envelope)
                if (relayResult.ok) {
                    record("自动回退 Relay 成功 (在线 ${relayResult.delivered} 台)")
                } else {
                    record("BLE 未连接且 Relay 失败: ${relayResult.error}")
                }
            }
        }
    }

    private suspend fun sendViaBle(envelope: ByteArray): String {
        val sent = bleManager.sendEnvelope(envelope)
        return if (sent > 0) {
            record("BLE 发送成功 ($sent 台设备)")
        } else {
            record("BLE 发送失败: 无已连接电脑")
        }
    }

    private suspend fun sendViaRelay(settings: AppSettings, msgId: String, envelope: ByteArray): String {
        val res = relayTransport.push(settings, msgId, envelope)
        return if (res.ok) {
            record("Relay 推送成功 (在线 ${res.delivered} 台)")
        } else {
            record("Relay 推送失败: ${res.error}")
        }
    }

    private fun record(message: String): String {
        val time = SimpleDateFormat("HH:mm:ss", Locale.getDefault()).format(Date())
        val line = "[$time] $message"
        _lastDeliveryStatus.value = line
        return line
    }
}
