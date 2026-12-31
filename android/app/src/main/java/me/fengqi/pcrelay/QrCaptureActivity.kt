package me.fengqi.pcrelay

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.view.View
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.updatePadding
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeCallback
import com.journeyapps.barcodescanner.DecoratedBarcodeView
import com.journeyapps.barcodescanner.DefaultDecoderFactory

class QrCaptureActivity : AppCompatActivity() {

    companion object {
        const val EXTRA_QR_CONTENT = "extra_qr_content"
    }

    private lateinit var barcodeView: DecoratedBarcodeView
    private var hasPermission = false

    private val cameraPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        hasPermission = granted
        if (granted) {
            startScanning()
        } else {
            Toast.makeText(this, "需要相机权限才能扫描二维码", Toast.LENGTH_SHORT).show()
            setResult(RESULT_CANCELED)
            finish()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_qr_capture)

        WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }

        val topBar = findViewById<View>(R.id.qrTopBar)
        val baseTop = topBar.paddingTop
        val baseLeft = topBar.paddingLeft
        val baseRight = topBar.paddingRight

        barcodeView = findViewById(R.id.barcodeScannerView)
        val statusView = barcodeView.statusView
        val baseStatusBottom = statusView?.paddingBottom ?: 0
        val extraBottomPx = (16 * resources.displayMetrics.density).toInt()

        ViewCompat.setOnApplyWindowInsetsListener(topBar) { view, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            view.updatePadding(
                left = baseLeft + bars.left,
                top = baseTop + bars.top,
                right = baseRight + bars.right,
            )
            statusView?.updatePadding(
                left = bars.left,
                right = bars.right,
                bottom = baseStatusBottom + bars.bottom + extraBottomPx,
            )
            insets
        }
        ViewCompat.requestApplyInsets(topBar)

        findViewById<View>(R.id.btnQrCancel).setOnClickListener {
            setResult(RESULT_CANCELED)
            finish()
        }

        statusView?.text = "将电脑端显示的二维码置于框内"
        barcodeView.barcodeView.decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))

        hasPermission = ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) ==
            PackageManager.PERMISSION_GRANTED
        if (hasPermission) {
            startScanning()
        } else {
            cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    private fun startScanning() {
        barcodeView.decodeSingle(BarcodeCallback { result ->
            val text = result.text ?: return@BarcodeCallback
            barcodeView.pause()
            setResult(RESULT_OK, Intent().putExtra(EXTRA_QR_CONTENT, text))
            finish()
        })
        barcodeView.resume()
    }

    override fun onResume() {
        super.onResume()
        if (hasPermission) {
            barcodeView.resume()
        }
    }

    override fun onPause() {
        barcodeView.pause()
        super.onPause()
    }
}
