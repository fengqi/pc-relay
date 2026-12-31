package me.fengqi.pcrelay

import android.content.Intent
import android.content.res.Configuration
import android.graphics.drawable.Drawable
import android.os.Bundle
import android.text.Editable
import android.text.TextWatcher
import android.util.LruCache
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.EditText
import android.widget.ImageView
import android.widget.ListView
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.updatePadding
import androidx.lifecycle.lifecycleScope
import com.google.android.material.button.MaterialButtonToggleGroup
import com.google.android.material.checkbox.MaterialCheckBox
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class AppFilterActivity : AppCompatActivity() {

    private data class AppEntry(
        val packageName: String,
        val label: String,
    )

    private lateinit var app: PCRelayApp
    private lateinit var modeGroup: MaterialButtonToggleGroup
    private lateinit var textCount: TextView
    private lateinit var listView: ListView

    private val iconCache = LruCache<String, Drawable>(48)
    private var currentMode: FilterMode = FilterMode.BLACKLIST
    private val selectedPackages = mutableSetOf<String>()
    private var allApps: List<AppEntry> = emptyList()
    private var visibleApps: List<AppEntry> = emptyList()
    private var searchQuery: String = ""

    private val adapter = object : BaseAdapter() {
        override fun getCount(): Int = visibleApps.size
        override fun getItem(position: Int): AppEntry = visibleApps[position]
        override fun getItemId(position: Int): Long = position.toLong()

        override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
            val view = convertView ?: LayoutInflater.from(parent.context)
                .inflate(R.layout.item_app_filter, parent, false)
            val entry = visibleApps[position]
            val iconView = view.findViewById<ImageView>(R.id.imgAppIcon)
            iconView.tag = entry.packageName

            val cached = iconCache.get(entry.packageName)
            if (cached != null) {
                iconView.setImageDrawable(cached)
            } else {
                iconView.setImageDrawable(null)
                val pkg = entry.packageName
                lifecycleScope.launch {
                    val loaded = withContext(Dispatchers.IO) {
                        runCatching { packageManager.getApplicationIcon(pkg) }.getOrNull()
                    }
                    if (loaded != null) {
                        iconCache.put(pkg, loaded)
                        if (iconView.tag == pkg) {
                            iconView.setImageDrawable(loaded)
                        }
                    }
                }
            }

            view.findViewById<TextView>(R.id.textAppLabel).text = entry.label
            view.findViewById<TextView>(R.id.textAppPkg).text = entry.packageName
            view.findViewById<MaterialCheckBox>(R.id.checkAppSelected).isChecked =
                entry.packageName in selectedPackages
            return view
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_app_filter)
        app = application as PCRelayApp

        val isNight = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = !isNight
            isAppearanceLightNavigationBars = !isNight
        }

        val root = findViewById<View>(R.id.filterRoot)
        ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            view.updatePadding(
                left = bars.left,
                top = bars.top,
                right = bars.right,
                bottom = bars.bottom,
            )
            insets
        }
        ViewCompat.requestApplyInsets(root)

        val settings = app.settingsStore.load()
        currentMode = settings.filterMode
        selectedPackages.addAll(settings.filteredPackages)

        modeGroup = findViewById(R.id.filterModeGroup)
        textCount = findViewById(R.id.textFilterCount)
        listView = findViewById(R.id.listFilterApps)

        modeGroup.check(
            if (currentMode == FilterMode.WHITELIST) R.id.btnFilterWhitelist else R.id.btnFilterBlacklist
        )
        modeGroup.addOnButtonCheckedListener { _, checkedId, isChecked ->
            if (!isChecked) return@addOnButtonCheckedListener
            currentMode = if (checkedId == R.id.btnFilterWhitelist) FilterMode.WHITELIST else FilterMode.BLACKLIST
            updateCountLabel()
        }

        findViewById<View>(R.id.btnFilterCancel).setOnClickListener {
            finish()
        }
        findViewById<View>(R.id.btnFilterSave).setOnClickListener {
            val latest = app.settingsStore.load()
            app.settingsStore.save(
                latest.copy(
                    filterMode = currentMode,
                    filteredPackages = selectedPackages.toSet(),
                )
            )
            setResult(RESULT_OK)
            finish()
        }
        findViewById<View>(R.id.btnFilterClear).setOnClickListener {
            selectedPackages.clear()
            updateCountLabel()
            adapter.notifyDataSetChanged()
        }

        findViewById<EditText>(R.id.editFilterSearch).addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                searchQuery = s?.toString()?.trim().orEmpty()
                applySearch()
            }
        })

        listView.adapter = adapter
        listView.setOnItemClickListener { _, _, position, _ ->
            val pkg = visibleApps[position].packageName
            if (!selectedPackages.add(pkg)) {
                selectedPackages.remove(pkg)
            }
            updateCountLabel()
            adapter.notifyDataSetChanged()
        }

        updateCountLabel()
        loadInstalledApps()
    }

    private fun loadInstalledApps() {
        lifecycleScope.launch {
            val loaded = withContext(Dispatchers.IO) {
                val pm = packageManager
                val launcherIntent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
                pm.queryIntentActivities(launcherIntent, 0)
                    .map { it.activityInfo.packageName }
                    .distinct()
                    .filter { it != packageName }
                    .mapNotNull { pkg ->
                        runCatching {
                            val info = pm.getApplicationInfo(pkg, 0)
                            AppEntry(
                                packageName = pkg,
                                label = pm.getApplicationLabel(info).toString(),
                            )
                        }.getOrNull()
                    }
                    .sortedWith(
                        compareByDescending<AppEntry> { it.packageName in selectedPackages }
                            .thenBy { it.label.lowercase() }
                    )
            }
            allApps = loaded
            applySearch()
        }
    }

    private fun applySearch() {
        visibleApps = if (searchQuery.isEmpty()) {
            allApps
        } else {
            val q = searchQuery.lowercase()
            allApps.filter {
                it.label.lowercase().contains(q) || it.packageName.lowercase().contains(q)
            }
        }
        adapter.notifyDataSetChanged()
    }

    private fun updateCountLabel() {
        val hint = if (currentMode == FilterMode.WHITELIST) "仅转发" else "排除"
        textCount.text = "当前模式：$hint（已选 ${selectedPackages.size} 个应用）"
    }

    override fun onDestroy() {
        iconCache.evictAll()
        super.onDestroy()
    }
}
