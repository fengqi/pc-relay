package me.fengqi.pcrelay

import android.Manifest
import android.content.ComponentName
import android.content.Intent
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.widget.Button
import android.widget.EditText
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.updatePadding
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.google.android.material.button.MaterialButtonToggleGroup
import com.google.android.material.materialswitch.MaterialSwitch
import kotlinx.coroutines.launch
import java.util.UUID

class MainActivity : AppCompatActivity() {

    private lateinit var app: PCRelayApp
    private lateinit var switchEnabled: MaterialSwitch
    private lateinit var switchSkipWhenUnlocked: MaterialSwitch
    private lateinit var modeGroup: MaterialButtonToggleGroup
    private lateinit var textStatus: TextView
    private lateinit var textLastDelivery: TextView
    private lateinit var textPairingInfo: TextView
    private lateinit var textBoundDevices: TextView
    private lateinit var textFilterSummary: TextView

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) {
        app.dispatcher.syncRuntimeState()
        refreshUi()
    }

    private val qrScanLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        if (result.resultCode != RESULT_OK) return@registerForActivityResult
        val content = result.data?.getStringExtra(QrCaptureActivity.EXTRA_QR_CONTENT) ?: return@registerForActivityResult
        val ok = app.settingsStore.importPairingUri(content) != null
        if (ok) {
            app.dispatcher.syncRuntimeState()
            refreshUi()
            Toast.makeText(this, "扫码导入配对码成功", Toast.LENGTH_SHORT).show()
        } else {
            Toast.makeText(this, "二维码不是有效的 pcrelay:// 配对码", Toast.LENGTH_SHORT).show()
        }
    }

    private val appFilterLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) {
        refreshUi()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        app = application as PCRelayApp

        val isNight = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = !isNight
            isAppearanceLightNavigationBars = !isNight
        }

        val rootScroll = findViewById<ScrollView>(R.id.rootScroll)
        val baseLeft = rootScroll.paddingLeft
        val baseTop = rootScroll.paddingTop
        val baseRight = rootScroll.paddingRight
        val baseBottom = rootScroll.paddingBottom
        ViewCompat.setOnApplyWindowInsetsListener(rootScroll) { view, windowInsets ->
            val bars = windowInsets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            view.updatePadding(
                left = baseLeft + bars.left,
                top = baseTop + bars.top,
                right = baseRight + bars.right,
                bottom = baseBottom + bars.bottom,
            )
            windowInsets
        }
        ViewCompat.requestApplyInsets(rootScroll)

        switchEnabled = findViewById(R.id.switchEnabled)
        switchSkipWhenUnlocked = findViewById(R.id.switchSkipWhenUnlocked)
        modeGroup = findViewById(R.id.modeToggleGroup)
        textStatus = findViewById(R.id.textStatus)
        textLastDelivery = findViewById(R.id.textLastDelivery)
        textPairingInfo = findViewById(R.id.textPairingInfo)
        textBoundDevices = findViewById(R.id.textBoundDevices)
        textFilterSummary = findViewById(R.id.textFilterSummary)

        switchEnabled.setOnCheckedChangeListener { _, isChecked ->
            val current = app.settingsStore.load()
            if (current.enabled != isChecked) {
                app.settingsStore.save(current.copy(enabled = isChecked))
                app.dispatcher.syncRuntimeState()
                refreshUi()
            }
        }

        switchSkipWhenUnlocked.setOnCheckedChangeListener { _, isChecked ->
            val current = app.settingsStore.load()
            if (current.skipWhenScreenUnlocked != isChecked) {
                app.settingsStore.save(current.copy(skipWhenScreenUnlocked = isChecked))
            }
        }

        modeGroup.addOnButtonCheckedListener { _, checkedId, isChecked ->
            if (!isChecked) return@addOnButtonCheckedListener
            val mode = when (checkedId) {
                R.id.btnModeBle -> TransportMode.BLE_ONLY
                R.id.btnModeRelay -> TransportMode.RELAY_ONLY
                else -> TransportMode.AUTO
            }
            val current = app.settingsStore.load()
            if (current.transportMode != mode) {
                app.settingsStore.save(current.copy(transportMode = mode))
                app.dispatcher.syncRuntimeState()
                refreshUi()
            }
        }

        findViewById<Button>(R.id.btnGrantListener).setOnClickListener {
            startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
        }
        findViewById<Button>(R.id.btnGrantBle).setOnClickListener {
            requestRuntimePermissions()
        }
        findViewById<Button>(R.id.btnBatteryOpt).setOnClickListener {
            requestIgnoreBatteryOptimizations()
        }
        findViewById<Button>(R.id.btnScanPairingQr).setOnClickListener {
            qrScanLauncher.launch(Intent(this, QrCaptureActivity::class.java))
        }
        findViewById<Button>(R.id.btnImportPairing).setOnClickListener {
            showImportPairingDialog()
        }
        findViewById<Button>(R.id.btnScanBle).setOnClickListener {
            showBleScanDialog()
        }
        findViewById<Button>(R.id.btnManageBle).setOnClickListener {
            showBoundDevicesDialog()
        }
        findViewById<Button>(R.id.btnFilterApps).setOnClickListener {
            appFilterLauncher.launch(Intent(this, AppFilterActivity::class.java))
        }
        findViewById<Button>(R.id.btnSendTest).setOnClickListener {
            lifecycleScope.launch {
                val payload = NotificationPayload(
                    id = UUID.randomUUID().toString(),
                    ts = System.currentTimeMillis(),
                    pkg = packageName,
                    app = "PC Relay",
                    title = "连接测试",
                    text = "来自 ${Build.MODEL} 的测试通知",
                    device = Build.MODEL.orEmpty(),
                )
                val result = app.dispatcher.dispatchSuspend(payload)
                Toast.makeText(this@MainActivity, result, Toast.LENGTH_SHORT).show()
            }
        }

        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                launch {
                    app.bleManager.statusSummary.collect { refreshUi() }
                }
                launch {
                    app.dispatcher.lastDeliveryStatus.collect { textLastDelivery.text = "最近投递：$it" }
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        app.dispatcher.syncRuntimeState()
        refreshUi()
    }

    private fun refreshUi() {
        val settings = app.settingsStore.load()
        switchEnabled.isChecked = settings.enabled
        switchSkipWhenUnlocked.isChecked = settings.skipWhenScreenUnlocked

        val targetModeBtn = when (settings.transportMode) {
            TransportMode.AUTO -> R.id.btnModeAuto
            TransportMode.BLE_ONLY -> R.id.btnModeBle
            TransportMode.RELAY_ONLY -> R.id.btnModeRelay
        }
        if (modeGroup.checkedButtonId != targetModeBtn) {
            modeGroup.check(targetModeBtn)
        }

        val listenerOk = isNotificationListenerEnabled()
        val blePermOk = app.bleManager.hasBlePermissions()
        val batteryOk = isIgnoringBatteryOptimizations()

        textStatus.text = buildString {
            appendLine("通知读取权限：${if (listenerOk) "已授予" else "未授予（必需）"}")
            appendLine("蓝牙运行时权限：${if (blePermOk) "已授予" else "未授予"}")
            appendLine("后台省电白名单：${if (batteryOk) "已豁免" else "未豁免（建议开启）"}")
            append("BLE 状态：${app.bleManager.statusSummary.value}")
        }

        val hasKey = settings.e2eeKeyBytes() != null
        textPairingInfo.text = if (hasKey) {
            val relayText = settings.relayUrl.ifBlank { "未配置（仅蓝牙）" }
            "通道：${settings.channelId.take(8)}...  |  E2EE 密钥：已导入\nRelay：$relayText"
        } else {
            "尚未导入配对码（请从 Mac / Windows 端复制 pcrelay://... 后导入）"
        }

        textBoundDevices.text = if (settings.boundDevices.isEmpty()) {
            "已绑定电脑：无"
        } else {
            "已绑定电脑：" + settings.boundDevices.joinToString("、") { "${it.name} (${it.address})" }
        }

        textFilterSummary.text = "过滤策略：${settings.filterMode.label}（已选 ${settings.filteredPackages.size} 个应用）"
    }

    private fun requestRuntimePermissions() {
        val perms = buildList {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                add(Manifest.permission.BLUETOOTH_SCAN)
                add(Manifest.permission.BLUETOOTH_CONNECT)
            } else {
                add(Manifest.permission.ACCESS_FINE_LOCATION)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                add(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
        permissionLauncher.launch(perms.toTypedArray())
    }

    private fun requestIgnoreBatteryOptimizations() {
        val intent = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS).apply {
            data = Uri.parse("package:$packageName")
        }
        runCatching { startActivity(intent) }.onFailure {
            startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
        }
    }

    private fun isNotificationListenerEnabled(): Boolean {
        val flat = Settings.Secure.getString(contentResolver, "enabled_notification_listeners").orEmpty()
        val expected = ComponentName(this, RelayNotificationListenerService::class.java).flattenToString()
        return flat.split(':').any { it.equals(expected, ignoreCase = true) }
    }

    private fun isIgnoringBatteryOptimizations(): Boolean {
        val pm = getSystemService(PowerManager::class.java) ?: return false
        return pm.isIgnoringBatteryOptimizations(packageName)
    }

    private fun showImportPairingDialog() {
        val input = EditText(this).apply {
            hint = "pcrelay://v1?channel=...&key=..."
        }
        AlertDialog.Builder(this)
            .setTitle("导入桌面端配对码")
            .setView(input)
            .setPositiveButton("导入") { _, _ ->
                val ok = app.settingsStore.importPairingUri(input.text.toString()) != null
                if (ok) {
                    app.dispatcher.syncRuntimeState()
                    refreshUi()
                    Toast.makeText(this, "配对码导入成功", Toast.LENGTH_SHORT).show()
                } else {
                    Toast.makeText(this, "配对码格式无效", Toast.LENGTH_SHORT).show()
                }
            }
            .setNegativeButton("取消", null)
            .show()
    }

    private fun showBleScanDialog() {
        if (!app.bleManager.hasBlePermissions()) {
            requestRuntimePermissions()
            return
        }

        val found = mutableListOf<DiscoveredBleDevice>()
        val adapter = android.widget.ArrayAdapter(
            this,
            android.R.layout.simple_list_item_1,
            mutableListOf("正在扫描附近的 PC Relay 电脑..."),
        )
        val dialog = AlertDialog.Builder(this)
            .setTitle("扫描附近电脑 (BLE)")
            .setAdapter(adapter) { _, which ->
                if (which in found.indices) {
                    bindBleDevice(found[which])
                }
            }
            .setNegativeButton("关闭", null)
            .create()

        dialog.setOnDismissListener { app.bleManager.stopScan() }
        dialog.show()

        app.bleManager.startScan { devices ->
            runOnUiThread {
                found.clear()
                found.addAll(devices)
                adapter.clear()
                if (devices.isEmpty()) {
                    adapter.add("正在扫描附近的 PC Relay 电脑...")
                } else {
                    adapter.addAll(devices.map { "${it.name}\n${it.address}  (RSSI ${it.rssi})" })
                }
                adapter.notifyDataSetChanged()
            }
        }
    }

    private fun bindBleDevice(picked: DiscoveredBleDevice) {
        val current = app.settingsStore.load()
        val updatedList = current.boundDevices
            .filterNot { it.address.equals(picked.address, ignoreCase = true) } +
            BoundBleDevice(picked.address, picked.name)
        app.settingsStore.save(current.copy(boundDevices = updatedList))
        app.bleManager.ensureBond(picked.address)
        app.dispatcher.syncRuntimeState()
        refreshUi()
        Toast.makeText(this, "已绑定 ${picked.name}，正在建立自动回连", Toast.LENGTH_SHORT).show()
    }

    private fun showBoundDevicesDialog() {
        val current = app.settingsStore.load()
        if (current.boundDevices.isEmpty()) {
            Toast.makeText(this, "当前没有已绑定的蓝牙电脑", Toast.LENGTH_SHORT).show()
            return
        }
        val labels = current.boundDevices.map { "${it.name} (${it.address})" }.toTypedArray()
        AlertDialog.Builder(this)
            .setTitle("点击解除绑定")
            .setItems(labels) { _, which ->
                val target = current.boundDevices[which]
                val next = current.boundDevices.filterNot { it.address == target.address }
                app.settingsStore.save(current.copy(boundDevices = next))
                app.dispatcher.syncRuntimeState()
                refreshUi()
            }
            .setNegativeButton("取消", null)
            .show()
    }
}
