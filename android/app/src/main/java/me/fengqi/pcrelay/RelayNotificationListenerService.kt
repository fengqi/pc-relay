package me.fengqi.pcrelay

import android.app.KeyguardManager
import android.app.Notification
import android.os.Build
import android.os.PowerManager
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

class RelayNotificationListenerService : NotificationListenerService() {

    private data class PostedRecord(
        val title: String,
        val text: String,
        val postedAtMs: Long,
    )

    private val activeKeys = ConcurrentHashMap<String, PostedRecord>()

    override fun onListenerConnected() {
        super.onListenerConnected()
        (application as PCRelayApp).dispatcher.syncRuntimeState()
    }

    override fun onListenerDisconnected() {
        activeKeys.clear()
        super.onListenerDisconnected()
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        sbn?.key?.let { activeKeys.remove(it) }
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        if (sbn == null) return
        val pkg = sbn.packageName ?: return
        if (pkg == packageName) return

        val app = application as PCRelayApp
        val settings = app.settingsStore.load()
        if (!settings.enabled) return
        if (settings.skipWhenScreenUnlocked && isDeviceInUse()) return
        if (!settings.isPackageAllowed(pkg)) return

        val notification = sbn.notification ?: return
        if (settings.ignoreOngoing && (notification.flags and Notification.FLAG_ONGOING_EVENT) != 0) {
            return
        }
        if ((notification.flags and Notification.FLAG_GROUP_SUMMARY) != 0) {
            return
        }

        val extras = notification.extras ?: return
        // Skip download/upload/sync progress bar notifications; completion notifications have no progress bar.
        if (notification.category == Notification.CATEGORY_PROGRESS ||
            extras.getInt(Notification.EXTRA_PROGRESS_MAX, 0) > 0 ||
            extras.getBoolean(Notification.EXTRA_PROGRESS_INDETERMINATE, false)
        ) {
            return
        }

        val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.trim().orEmpty()
        val bigText = extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()?.trim().orEmpty()
        val text = bigText.ifEmpty {
            extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()?.trim().orEmpty()
        }
        val subText = extras.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString()?.trim().orEmpty()

        if (title.isEmpty() && text.isEmpty()) return

        val key = sbn.key
        val now = System.currentTimeMillis()
        val prev = activeKeys[key]
        if (prev != null) {
            if ((notification.flags and Notification.FLAG_ONLY_ALERT_ONCE) != 0) {
                return
            }
            if (prev.title == title && prev.text == text && now - prev.postedAtMs < 5_000L) {
                return
            }
        }
        activeKeys[key] = PostedRecord(title = title, text = text, postedAtMs = now)

        val appName = resolveAppLabel(pkg)
        val payload = NotificationPayload(
            id = UUID.randomUUID().toString(),
            ts = sbn.postTime,
            pkg = pkg,
            app = appName,
            title = title.ifEmpty { appName },
            text = text,
            subText = subText,
            device = Build.MODEL.orEmpty(),
        )
        app.dispatcher.dispatch(payload)
    }

    /**
     * Returns true when the display is interactive and unlocked, indicating the user is actively using the phone.
     */
    private fun isDeviceInUse(): Boolean {
        val powerManager = getSystemService(PowerManager::class.java) ?: return false
        if (!powerManager.isInteractive) return false
        val keyguardManager = getSystemService(KeyguardManager::class.java) ?: return false
        return !keyguardManager.isKeyguardLocked
    }

    private fun resolveAppLabel(pkg: String): String {
        return runCatching {
            val info = packageManager.getApplicationInfo(pkg, 0)
            packageManager.getApplicationLabel(info).toString()
        }.getOrDefault(pkg)
    }
}
