package me.fengqi.pcrelay

import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger

data class DiscoveredBleDevice(
    val address: String,
    val name: String,
    val rssi: Int,
)

/**
 * Manages persistent BLE Central connections (`autoConnect = true`) to one or more bound PCs
 * and serializes chunked GATT writes according to the 4-byte frame header protocol.
 */
@SuppressLint("MissingPermission")
class BleTransportManager(private val context: Context) {

    companion object {
        private val CCCD_UUID: UUID = UUID.fromString("00002902-0000-1000-8000-00805F9B34FB")
    }

    private class PeerSession(
        val device: BoundBleDevice,
        var gatt: BluetoothGatt? = null,
        @Volatile var writeChar: BluetoothGattCharacteristic? = null,
        @Volatile var statusChar: BluetoothGattCharacteristic? = null,
        @Volatile var ready: Boolean = false,
        @Volatile var refreshedOnce: Boolean = false,
        @Volatile var cccdRetried: Boolean = false,
        @Volatile var connected: Boolean = false,
        @Volatile var mtu: Int = 23,
        val writeMutex: Mutex = Mutex(),
        @Volatile var pendingWrite: CompletableDeferred<Boolean>? = null,
    )

    private val mainHandler = Handler(Looper.getMainLooper())
    private val bluetoothManager = context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
    private val adapter: BluetoothAdapter? get() = bluetoothManager?.adapter
    private val sessions = ConcurrentHashMap<String, PeerSession>()
    private val seqCounter = AtomicInteger(0)

    @Volatile
    var onPeerReady: (() -> Unit)? = null

    private val _statusSummary = MutableStateFlow("未绑定蓝牙设备")
    val statusSummary: StateFlow<String> = _statusSummary

    private var activeScanCallback: ScanCallback? = null

    fun hasBlePermissions(): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            ContextCompat.checkSelfPermission(context, android.Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED &&
                ContextCompat.checkSelfPermission(context, android.Manifest.permission.BLUETOOTH_SCAN) == PackageManager.PERMISSION_GRANTED
        } else {
            ContextCompat.checkSelfPermission(context, android.Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
        }
    }

    fun isAnyConnected(): Boolean = sessions.values.any { it.connected && it.ready && it.writeChar != null }

    /**
     * Synchronizes persistent autoConnect GATT sessions with the saved bound device list.
     */
    fun syncBoundDevices(devices: List<BoundBleDevice>, bleActive: Boolean) {
        if (!bleActive) {
            disconnectAll()
            _statusSummary.value = "蓝牙通道已停用"
            return
        }
        if (!hasBlePermissions()) {
            _statusSummary.value = "缺少蓝牙权限"
            return
        }
        val btAdapter = adapter
        if (btAdapter == null || !btAdapter.isEnabled) {
            _statusSummary.value = "系统蓝牙未开启"
            return
        }

        val wanted = devices.associateBy { it.address }

        // Close sessions removed by user.
        for ((addr, session) in sessions.entries.toList()) {
            if (addr !in wanted) {
                closeSession(session)
                sessions.remove(addr)
            }
        }

        // Open autoConnect GATT sessions for newly bound PCs.
        for (bound in devices) {
            if (sessions.containsKey(bound.address)) continue
            val remote = runCatching { btAdapter.getRemoteDevice(bound.address) }.getOrNull() ?: continue
            val session = PeerSession(bound)
            sessions[bound.address] = session
            session.gatt = remote.connectGatt(
                context,
                true, // Delegate background reconnect to Bluetooth controller hardware.
                buildGattCallback(session),
                BluetoothDevice.TRANSPORT_LE,
            )
        }

        refreshStatusSummary()
    }

    fun disconnectAll() {
        for (session in sessions.values) {
            closeSession(session)
        }
        sessions.clear()
    }

    private fun closeSession(session: PeerSession) {
        session.connected = false
        session.ready = false
        session.refreshedOnce = false
        session.cccdRetried = false
        session.writeChar = null
        session.statusChar = null
        session.pendingWrite?.complete(false)
        val gatt = session.gatt
        session.gatt = null
        gatt?.close()
    }

    /**
     * Requests OS-level Bluetooth bonding so RPA address rotation on macOS/Windows does not break autoConnect.
     */
    fun ensureBond(address: String) {
        if (!hasBlePermissions()) return
        val remote = runCatching { adapter?.getRemoteDevice(address) }.getOrNull() ?: return
        if (remote.bondState == BluetoothDevice.BOND_NONE) {
            remote.createBond()
        }
    }

    fun startScan(onFound: (List<DiscoveredBleDevice>) -> Unit) {
        stopScan()
        if (!hasBlePermissions()) return
        val scanner = adapter?.bluetoothLeScanner ?: return

        val discovered = LinkedHashMap<String, DiscoveredBleDevice>()
        val filter = ScanFilter.Builder()
            .setServiceUuid(ParcelUuid(ProtocolConstants.BLE_SERVICE_UUID))
            .build()
        val settings = ScanSettings.Builder()
            .setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY)
            .build()

        val callback = object : ScanCallback() {
            override fun onScanResult(callbackType: Int, result: ScanResult) {
                val addr = result.device?.address ?: return
                val advName = result.scanRecord?.deviceName
                val devName = advName?.takeIf { it.isNotBlank() }
                    ?: result.device.name?.takeIf { it.isNotBlank() }
                    ?: addr
                discovered[addr] = DiscoveredBleDevice(addr, devName, result.rssi)
                onFound(discovered.values.toList())
            }
        }
        activeScanCallback = callback
        scanner.startScan(listOf(filter), settings, callback)
    }

    fun stopScan() {
        val cb = activeScanCallback ?: return
        activeScanCallback = null
        if (hasBlePermissions()) {
            runCatching { adapter?.bluetoothLeScanner?.stopScan(cb) }
        }
    }

    /**
     * Sends an encrypted envelope to all currently ready BLE peers.
     * Returns the number of peers that acknowledged the full transfer.
     */
    suspend fun sendEnvelope(envelope: ByteArray): Int {
        val readyPeers = sessions.values.filter { it.connected && it.ready && it.writeChar != null && it.gatt != null }
        if (readyPeers.isEmpty()) return 0

        var successCount = 0
        for (peer in readyPeers) {
            if (sendToPeer(peer, envelope)) {
                successCount++
            }
        }
        return successCount
    }

    private suspend fun sendToPeer(peer: PeerSession, envelope: ByteArray): Boolean {
        return peer.writeMutex.withLock {
            val gatt = peer.gatt ?: return@withLock false
            val char = peer.writeChar ?: return@withLock false
            if (!peer.connected) return@withLock false

            // Effective ATT payload is (MTU - 3); 4 bytes reserved for chunk header.
            val maxChunkPayload = (peer.mtu - 3 - 4).coerceAtLeast(16)
            val totalChunks = (envelope.size + maxChunkPayload - 1) / maxChunkPayload
            if (totalChunks <= 0 || totalChunks > 255) return@withLock false

            val seq = seqCounter.incrementAndGet() and 0xFFFF
            for (idx in 0 until totalChunks) {
                val start = idx * maxChunkPayload
                val end = minOf(start + maxChunkPayload, envelope.size)
                val partLen = end - start

                val frame = ByteArray(4 + partLen)
                frame[0] = ((seq shr 8) and 0xFF).toByte()
                frame[1] = (seq and 0xFF).toByte()
                frame[2] = idx.toByte()
                frame[3] = totalChunks.toByte()
                System.arraycopy(envelope, start, frame, 4, partLen)

                val ok = writeSingleChunk(peer, gatt, char, frame)
                if (!ok) return@withLock false
            }
            true
        }
    }

    private suspend fun writeSingleChunk(
        peer: PeerSession,
        gatt: BluetoothGatt,
        char: BluetoothGattCharacteristic,
        frame: ByteArray,
    ): Boolean {
        val deferred = CompletableDeferred<Boolean>()
        peer.pendingWrite = deferred

        val initiated = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            gatt.writeCharacteristic(
                char,
                frame,
                BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT,
            ) == BluetoothStatusCodes.SUCCESS
        } else {
            @Suppress("DEPRECATION")
            run {
                char.writeType = BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
                char.value = frame
                gatt.writeCharacteristic(char)
            }
        }

        if (!initiated) {
            peer.pendingWrite = null
            return false
        }

        val completed = withTimeoutOrNull(4000L) { deferred.await() } ?: false
        if (peer.pendingWrite === deferred) {
            peer.pendingWrite = null
        }
        return completed
    }

    private fun buildGattCallback(session: PeerSession): BluetoothGattCallback {
        return object : BluetoothGattCallback() {
            override fun onConnectionStateChange(gatt: BluetoothGatt, status: Int, newState: Int) {
                if (newState == BluetoothProfile.STATE_CONNECTED) {
                    session.connected = true
                    session.ready = false
                    session.mtu = 23
                    refreshStatusSummary()
                    if (!gatt.requestMtu(517)) {
                        gatt.discoverServices()
                    }
                } else if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                    session.connected = false
                    session.ready = false
                    session.refreshedOnce = false
                    session.cccdRetried = false
                    session.writeChar = null
                    session.statusChar = null
                    session.pendingWrite?.complete(false)
                    refreshStatusSummary()
                    // Keep gatt open because autoConnect=true lets hardware reconnect automatically.
                }
            }

            override fun onMtuChanged(gatt: BluetoothGatt, mtu: Int, status: Int) {
                if (status == BluetoothGatt.GATT_SUCCESS && mtu >= 23) {
                    session.mtu = mtu
                }
                gatt.discoverServices()
                refreshStatusSummary()
            }

            override fun onServicesDiscovered(gatt: BluetoothGatt, status: Int) {
                if (status != BluetoothGatt.GATT_SUCCESS) {
                    session.writeChar = null
                    session.ready = false
                    refreshStatusSummary()
                    return
                }
                val service = gatt.getService(ProtocolConstants.BLE_SERVICE_UUID)
                session.writeChar = service?.getCharacteristic(ProtocolConstants.BLE_WRITE_CHAR_UUID)
                val statusChar = service?.getCharacteristic(ProtocolConstants.BLE_STATUS_CHAR_UUID)
                session.statusChar = statusChar

                // Subscribe to the Notify characteristic so macOS bluetoothd keeps the BLE link alive
                // and desktop clients can track live connected phone count.
                if (session.writeChar != null && statusChar != null) {
                    if (statusChar.getDescriptor(CCCD_UUID) == null && !session.refreshedOnce) {
                        // Clear stale Android GATT cache when desktop upgrades 7C5A0003 to include Notify/CCCD.
                        // BluetoothGatt.refresh() runs asynchronously in the Bluetooth stack, so wait briefly
                        // before triggering a fresh service discovery.
                        session.refreshedOnce = true
                        if (refreshGattCache(gatt)) {
                            mainHandler.postDelayed({
                                if (session.connected && session.gatt === gatt && !gatt.discoverServices()) {
                                    markPeerReady(session)
                                }
                            }, 300L)
                            return
                        }
                    }
                    if (subscribeStatusCharacteristic(gatt, statusChar)) {
                        refreshStatusSummary()
                        return
                    }
                }

                markPeerReady(session)
            }

            override fun onDescriptorWrite(
                gatt: BluetoothGatt,
                descriptor: BluetoothGattDescriptor,
                status: Int,
            ) {
                if (descriptor.uuid != CCCD_UUID) return
                if (status != BluetoothGatt.GATT_SUCCESS && !session.cccdRetried) {
                    session.cccdRetried = true
                    mainHandler.postDelayed({
                        if (!session.connected || session.gatt !== gatt) return@postDelayed
                        val statusChar = session.statusChar
                        if (!subscribeStatusCharacteristic(gatt, statusChar)) {
                            markPeerReady(session)
                        }
                    }, 500L)
                    return
                }
                markPeerReady(session)
            }

            override fun onCharacteristicWrite(
                gatt: BluetoothGatt,
                characteristic: BluetoothGattCharacteristic,
                status: Int,
            ) {
                session.pendingWrite?.complete(status == BluetoothGatt.GATT_SUCCESS)
            }
        }
    }

    private fun markPeerReady(session: PeerSession) {
        session.ready = session.writeChar != null
        refreshStatusSummary()
        if (session.ready) {
            onPeerReady?.invoke()
        }
    }

    private fun refreshGattCache(gatt: BluetoothGatt): Boolean {
        return runCatching {
            val method = gatt.javaClass.getMethod("refresh")
            (method.invoke(gatt) as? Boolean) == true
        }.getOrDefault(false)
    }

    private fun subscribeStatusCharacteristic(
        gatt: BluetoothGatt,
        statusChar: BluetoothGattCharacteristic?,
    ): Boolean {
        if (statusChar == null) return false
        val cccd = statusChar.getDescriptor(CCCD_UUID) ?: return false
        gatt.setCharacteristicNotification(statusChar, true)
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            gatt.writeDescriptor(cccd, BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE) == BluetoothStatusCodes.SUCCESS
        } else {
            @Suppress("DEPRECATION")
            run {
                cccd.value = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
                gatt.writeDescriptor(cccd)
            }
        }
    }

    private fun refreshStatusSummary() {
        if (sessions.isEmpty()) {
            _statusSummary.value = "未绑定蓝牙设备"
            return
        }
        val ready = sessions.values.filter { it.connected && it.ready && it.writeChar != null }
        if (ready.isNotEmpty()) {
            val desc = ready.joinToString(", ") { "${it.device.name} (MTU ${it.mtu})" }
            _statusSummary.value = "已连接: $desc"
            return
        }
        val names = sessions.values.joinToString(", ") { it.device.name }
        _statusSummary.value = "等待自动回连: $names"
    }
}
