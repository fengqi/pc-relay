package me.fengqi.pcrelay

import android.app.Application

class PCRelayApp : Application() {
    lateinit var settingsStore: SettingsStore
        private set
    lateinit var bleManager: BleTransportManager
        private set
    lateinit var dispatcher: NotificationDispatcher
        private set

    override fun onCreate() {
        super.onCreate()
        settingsStore = SettingsStore(this)
        bleManager = BleTransportManager(this)
        dispatcher = NotificationDispatcher(settingsStore, bleManager)
        dispatcher.syncRuntimeState()
    }
}
