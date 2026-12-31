package me.fengqi.pcrelay

import android.util.Base64
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

data class RelayPushResult(
    val ok: Boolean,
    val delivered: Int = 0,
    val error: String? = null,
)

class RelayTransport {
    suspend fun push(
        settings: AppSettings,
        msgId: String,
        envelope: ByteArray,
    ): RelayPushResult = withContext(Dispatchers.IO) {
        val baseUrl = settings.relayUrl.trim().trimEnd('/')
        if (baseUrl.isEmpty() || settings.channelId.isBlank()) {
            return@withContext RelayPushResult(ok = false, error = "Relay 地址或通道未配置")
        }

        val endpoint = "$baseUrl/v1/channels/${settings.channelId}/push"
        val bodyJson = JSONObject()
            .put("id", msgId)
            .put("envelope", Base64.encodeToString(envelope, Base64.NO_WRAP))
            .toString()
            .toByteArray(Charsets.UTF_8)

        var conn: HttpURLConnection? = null
        try {
            conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                connectTimeout = 5000
                readTimeout = 5000
                doOutput = true
                setRequestProperty("Content-Type", "application/json; charset=utf-8")
                if (settings.relayToken.isNotBlank()) {
                    setRequestProperty("Authorization", "Bearer ${settings.relayToken.trim()}")
                }
            }

            conn.outputStream.use { it.write(bodyJson) }
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val respText = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()

            if (code !in 200..299) {
                return@withContext RelayPushResult(ok = false, error = "HTTP $code")
            }

            val delivered = runCatching { JSONObject(respText).optInt("delivered", 0) }.getOrDefault(0)
            RelayPushResult(ok = true, delivered = delivered)
        } catch (e: Exception) {
            RelayPushResult(ok = false, error = e.message ?: e.javaClass.simpleName)
        } finally {
            conn?.disconnect()
        }
    }
}
