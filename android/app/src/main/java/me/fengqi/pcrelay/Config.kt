package me.fengqi.pcrelay

import android.content.Context
import android.net.Uri
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

object ProtocolConstants {
    val BLE_SERVICE_UUID: UUID = UUID.fromString("7C5A0001-9E4B-4F3A-B2D1-8E6F1A2B3C4D")
    val BLE_WRITE_CHAR_UUID: UUID = UUID.fromString("7C5A0002-9E4B-4F3A-B2D1-8E6F1A2B3C4D")
    val BLE_STATUS_CHAR_UUID: UUID = UUID.fromString("7C5A0003-9E4B-4F3A-B2D1-8E6F1A2B3C4D")
}

enum class TransportMode(val label: String) {
    AUTO("自动 (BLE优先)"),
    BLE_ONLY("仅蓝牙 (BLE)"),
    RELAY_ONLY("仅中转 (Relay)"),
}

enum class FilterMode(val label: String) {
    BLACKLIST("全部应用 (排除所选)"),
    WHITELIST("仅转发所选应用"),
}

data class BoundBleDevice(
    val address: String,
    val name: String,
)

data class AppSettings(
    val enabled: Boolean = true,
    val transportMode: TransportMode = TransportMode.AUTO,
    val channelId: String = "",
    val e2eeKeyBase64Url: String = "",
    val relayUrl: String = "",
    val relayToken: String = "",
    val boundDevices: List<BoundBleDevice> = emptyList(),
    val filterMode: FilterMode = FilterMode.BLACKLIST,
    val filteredPackages: Set<String> = emptySet(),
    val ignoreOngoing: Boolean = true,
    val skipWhenScreenUnlocked: Boolean = true,
) {
    fun e2eeKeyBytes(): ByteArray? {
        if (e2eeKeyBase64Url.isBlank()) return null
        return try {
            val decoded = Base64.decode(e2eeKeyBase64Url, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
            if (decoded.size == 32) decoded else null
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    fun isPackageAllowed(pkg: String): Boolean {
        return when (filterMode) {
            FilterMode.BLACKLIST -> pkg !in filteredPackages
            FilterMode.WHITELIST -> pkg in filteredPackages
        }
    }
}

class SettingsStore(context: Context) {
    private val prefs = context.getSharedPreferences("pc_relay_settings", Context.MODE_PRIVATE)

    fun load(): AppSettings {
        val modeName = prefs.getString("transport_mode", TransportMode.AUTO.name) ?: TransportMode.AUTO.name
        val filterName = prefs.getString("filter_mode", FilterMode.BLACKLIST.name) ?: FilterMode.BLACKLIST.name
        val devicesJson = prefs.getString("bound_devices", "[]") ?: "[]"
        val devices = parseDevices(devicesJson)
        val filtered = prefs.getStringSet("filtered_packages", emptySet())?.toSet() ?: emptySet()

        return AppSettings(
            enabled = prefs.getBoolean("enabled", true),
            transportMode = runCatching { TransportMode.valueOf(modeName) }.getOrDefault(TransportMode.AUTO),
            channelId = prefs.getString("channel_id", "") ?: "",
            e2eeKeyBase64Url = prefs.getString("e2ee_key", "") ?: "",
            relayUrl = prefs.getString("relay_url", "") ?: "",
            relayToken = prefs.getString("relay_token", "") ?: "",
            boundDevices = devices,
            filterMode = runCatching { FilterMode.valueOf(filterName) }.getOrDefault(FilterMode.BLACKLIST),
            filteredPackages = filtered,
            ignoreOngoing = prefs.getBoolean("ignore_ongoing", true),
            skipWhenScreenUnlocked = prefs.getBoolean("skip_when_unlocked", true),
        )
    }

    fun save(settings: AppSettings) {
        prefs.edit()
            .putBoolean("enabled", settings.enabled)
            .putString("transport_mode", settings.transportMode.name)
            .putString("channel_id", settings.channelId.trim())
            .putString("e2ee_key", settings.e2eeKeyBase64Url.trim())
            .putString("relay_url", settings.relayUrl.trim())
            .putString("relay_token", settings.relayToken.trim())
            .putString("bound_devices", serializeDevices(settings.boundDevices))
            .putString("filter_mode", settings.filterMode.name)
            .putStringSet("filtered_packages", settings.filteredPackages)
            .putBoolean("ignore_ongoing", settings.ignoreOngoing)
            .putBoolean("skip_when_unlocked", settings.skipWhenScreenUnlocked)
            .apply()
    }

    fun importPairingUri(rawUri: String): AppSettings? {
        val uri = runCatching { Uri.parse(rawUri.trim()) }.getOrNull() ?: return null
        if (!"pcrelay".equals(uri.scheme, ignoreCase = true) || !"v1".equals(uri.host, ignoreCase = true)) {
            return null
        }

        val channel = uri.getQueryParameter("channel")?.trim().orEmpty()
        val key = uri.getQueryParameter("key")?.trim().orEmpty()
        if (channel.length < 16 || key.isEmpty()) return null

        val keyBytes = runCatching {
            Base64.decode(key, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
        }.getOrNull() ?: return null
        if (keyBytes.size != 32) return null

        val current = load()
        val updated = current.copy(
            channelId = channel,
            e2eeKeyBase64Url = key,
            relayUrl = uri.getQueryParameter("relay")?.trim() ?: current.relayUrl,
            relayToken = uri.getQueryParameter("token")?.trim() ?: current.relayToken,
        )
        save(updated)
        return updated
    }

    private fun parseDevices(raw: String): List<BoundBleDevice> {
        return runCatching {
            val arr = JSONArray(raw)
            buildList {
                for (i in 0 until arr.length()) {
                    val obj = arr.getJSONObject(i)
                    val addr = obj.optString("address")
                    if (addr.isNotBlank()) {
                        add(BoundBleDevice(address = addr, name = obj.optString("name", addr)))
                    }
                }
            }
        }.getOrDefault(emptyList())
    }

    private fun serializeDevices(devices: List<BoundBleDevice>): String {
        val arr = JSONArray()
        for (d in devices) {
            arr.put(JSONObject().put("address", d.address).put("name", d.name))
        }
        return arr.toString()
    }
}
