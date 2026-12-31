package me.fengqi.pcrelay

import android.app.Notification
import android.os.Build
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import java.util.UUID

class RelayNotificationListenerService : NotificationListenerService() {

    override fun onListenerConnected() {
        super.onListenerConnected()
        (application as PCRelayApp).dispatcher.syncRuntimeState()
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        if (sbn == null) return
        val pkg = sbn.packageName ?: return
        if (pkg == packageName) return

        val app = application as PCRelayApp
        val settings = app.settingsStore.load()
        if (!settings.enabled) return
        if (!settings.isPackageAllowed(pkg)) return

        val notification = sbn.notification ?: return
        if (settings.ignoreOngoing && (notification.flags and Notification.FLAG_ONGOING_EVENT) != 0) {
            return
        }
        if ((notification.flags and Notification.FLAG_GROUP_SUMMARY) != 0) {
            return
        }

        val extras = notification.extras ?: return
        val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.trim().orEmpty()
        val bigText = extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()?.trim().orEmpty()
        val text = bigText.ifEmpty {
            extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()?.trim().orEmpty()
        }
        val subText = extras.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString()?.trim().orEmpty()

        if (title.isEmpty() && text.isEmpty()) return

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

    private fun resolveAppLabel(pkg: String): String {
        return runCatching {
            val info = packageManager.getApplicationInfo(pkg, 0)
            packageManager.getApplicationLabel(info).toString()
        }.getOrDefault(pkg)
    }
}
