package local.hearth.android

import android.app.AlertDialog
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.view.Gravity
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.lifecycleScope
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import de.romanozumbe.homenet.TunnelMode
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import local.hearth.android.AwayNet.PairState

/**
 * Settings → This device → Access from away: the WireGuard connection for this phone (from the home
 * network's pairing service, or imported by QR code, .conf file or pasted text; remove), how the app reaches the server now, and the
 * options (mode, idle time, DNS through the tunnel). Native, so it also works while the server
 * can't be reached (the error page and the setup page open it too).
 */
class AwayActivity : ComponentActivity() {
    private lateinit var col: LinearLayout
    private val away by lazy { AwayNet.get(this) }
    private val main = Handler(Looper.getMainLooper())
    private val listener = { paintStatus() }
    private var statusLine: TextView? = null
    private var statusDetail: TextView? = null
    private var stats: TextView? = null
    private var service: String? = null

    /** The browser opens by itself for a request made on this screen, not for one that goes on after a restart. */
    private var openBrowser = false

    private val openFile = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            val text = runCatching { contentResolver.openInputStream(uri)?.use { readLimited(it) } }.getOrNull()
            if (text == null) toast("Couldn't read the file") else import(text)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(20), dp(20), dp(20), dp(24)) }
        val scroll = ScrollView(this).apply { setBackgroundColor(BG); addView(col) }
        ViewCompat.setOnApplyWindowInsetsListener(scroll) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            WindowInsetsCompat.CONSUMED
        }
        setContentView(scroll)
        service = Prefs.awayService(this)
        build()
        lifecycleScope.launch {
            val found = withContext(Dispatchers.IO) { away.findService() }
            if (found != service) {
                service = found
                build()
            }
        }
        lifecycleScope.launch {
            var before = away.pairing.value
            away.pairing.collect { now ->
                if (now is PairState.Waiting && openBrowser) open(now.url)
                if (now is PairState.Idle && before is PairState.Waiting && away.configured) toast("Access from away is set up")
                before = now
                build()
            }
        }
    }

    override fun onStart() {
        super.onStart()
        away.listeners.add(listener)
        tick()
    }

    override fun onStop() {
        away.listeners.remove(listener)
        main.removeCallbacksAndMessages(null)
        super.onStop()
    }

    private fun open(url: String) {
        openBrowser = false
        if (runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }.isFailure) toast("No browser found")
    }

    /** Fresh counters every 3 s while the tunnel is up. */
    private fun tick() {
        if (away.status.value.tunnelUp) away.net.refreshStats()
        paintStatus()
        main.postDelayed({ tick() }, 3000)
    }

    private fun build() {
        col.removeAllViews()
        col.addView(text("Access from away", 24f, bold = true))
        col.addView(text(
            "Reach your Hearth on mobile data or another Wi-Fi through a WireGuard server at home (your own or the " +
                "FRITZ!Box). Only Hearth's own connections use it: no VPN for the whole phone, other VPN apps keep working. At home " +
                "the app connects directly.", color = MUTED,
        ))

        section("Now")
        statusLine = text("", 17f, bold = true).also { col.addView(it) }
        statusDetail = text("", color = MUTED).also { col.addView(it) }
        stats = text("", 13f, color = MUTED).also { col.addView(it) }
        col.addView(button("Check again") { away.net.recheck() })

        section("WireGuard connection")
        val summary = away.summary.value
        if (summary != null) {
            col.addView(text("Set up", bold = true))
            col.addView(text(summary, color = MUTED).apply { typeface = Typeface.MONOSPACE })
            away.unreachedAddress()?.let {
                col.addView(text(
                    "This connection doesn't reach $it. Use ${away.namedServer() ?: "the server's IP address instead, e.g. http://192.168.1.10:9330"} " +
                        "(Settings → This device → Change server).", color = ACCENT,
                ))
            }
            col.addView(button("Remove") { confirmRemove() })
        }
        if (service != null) pairing(summary != null)
        if (service != null) section("Or import a connection")
        if (summary == null || service != null) {
            col.addView(text(
                "In the FRITZ!Box: Internet → Permit Access → VPN (WireGuard) → Add connection → \"Connect a single device\", " +
                    "named e.g. \"Hearth phone\". Then import it here. Give Hearth its own connection (not the one of another " +
                    "app or of the phone's VPN app). The keys stay on this phone, encrypted.", color = MUTED,
            ))
        }
        col.addView(button(if (summary == null) "Scan QR code" else "Replace: scan QR code") { scanQr() })
        col.addView(button("Open a .conf file") { openFile.launch(arrayOf("*/*")) })
        col.addView(button("Paste text") { paste() })

        section("Options")
        col.addView(button("Use WireGuard: ${modeLabel(away.status.value.mode)}") { chooseMode() })
        col.addView(text(modeHint(away.status.value.mode), 13f, color = MUTED))
        col.addView(button("Disconnect after ${away.idleMinutes} min unused") { chooseIdle() })
        col.addView(text("Saves battery; the next request connects again.", 13f, color = MUTED))
        col.addView(button("DNS through WireGuard: ${away.dnsOverride.ifBlank { (away.defaultDns.ifBlank { "–" }) + " (from the configuration)" }}") { chooseDns() })
        col.addView(text(
            "Downloads keep following \"Download only on Wi-Fi\": mobile data counts as mobile data also through WireGuard. " +
                "The phone's player plays the original files, also when away.", 13f, color = MUTED,
        ))
        paintStatus()
    }

    /** Getting this phone's own access from the home network's service. */
    private fun pairing(replaces: Boolean) {
        val link = service ?: return
        when (val p = away.pairing.value) {
            is PairState.Waiting -> {
                col.addView(text("Allow it in the browser", bold = true))
                col.addView(text("Log in there and check that it shows the same number:", color = MUTED))
                col.addView(text(p.code.toCharArray().joinToString(" "), 34f, bold = true).apply { contentDescription = "Number ${p.code}" })
                col.addView(button("Open the browser again") { open(p.url) })
                col.addView(button("Cancel") { away.cancelPairing() })
            }
            is PairState.Asking -> col.addView(text("Asking ${Uri.parse(link).host} …", color = MUTED))
            else -> {
                if (p is PairState.Failed) col.addView(text(p.message, color = ACCENT))
                col.addView(text(
                    "Get this phone's own access from ${Uri.parse(link).host}: log in once in the browser and allow it. " +
                        "Do this at home. It only reaches Hearth.", color = MUTED,
                ))
                col.addView(button(if (replaces) "Set up again" else "Set up") { openBrowser = true; away.pair(link) })
            }
        }
    }

    private fun paintStatus() {
        val j = away.statusJson()
        statusLine?.text = j.optString("label")
        val detail = j.optString("detail").takeIf { it.isNotEmpty() && it != "null" }
        statusDetail?.text = if (!away.configured) "Without a WireGuard connection the app only reaches the server directly."
        else listOfNotNull(j.optString("network"), detail).joinToString(" · ")
        val st = away.status.value
        stats?.text = if (st.tunnelUp) {
            val ago = if (st.lastHandshake > 0) "${(System.currentTimeMillis() / 1000 - st.lastHandshake).coerceAtLeast(0)} s ago" else "–"
            "Last handshake $ago · received ${bytes(st.rxBytes)} · sent ${bytes(st.txBytes)}"
        } else ""
    }

    private fun import(text: String?) {
        if (text.isNullOrBlank()) return
        val err = away.import(text)
        toast(err ?: "WireGuard connection saved")
        build()
    }

    /**
     * The FRITZ!Box shows the configuration as a QR code. Google's code scanner (Play services)
     * needs no camera permission: it runs in its own screen and only returns the scanned text.
     */
    private fun scanQr() {
        val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(this, options).startScan()
            .addOnSuccessListener { import(it.rawValue) }
            .addOnFailureListener { toast("QR scanner not available: open the .conf file or paste the text instead") }
    }

    private fun paste() {
        val input = EditText(this).apply {
            hint = "[Interface]\nPrivateKey = …"
            typeface = Typeface.MONOSPACE
            textSize = 12f
            minLines = 6
            gravity = Gravity.TOP
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        }
        AlertDialog.Builder(this)
            .setTitle("WireGuard configuration")
            .setView(input)
            .setPositiveButton("Save") { _, _ -> import(input.text.toString().take(MAX_CONF)) }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun confirmRemove() {
        AlertDialog.Builder(this)
            .setTitle("Remove the WireGuard connection?")
            .setMessage(
                "Away from home the server can't be reached afterwards." +
                    if (away.store.access == null) " You can delete the connection in the FRITZ!Box too." else "",
            )
            .setPositiveButton("Remove") { _, _ ->
                away.remove { url -> toast("Not deleted at ${Uri.parse(url).host}, delete it there too") }
                build()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun chooseMode() {
        val modes = TunnelMode.entries
        AlertDialog.Builder(this)
            .setTitle("Use WireGuard")
            .setSingleChoiceItems(modes.map { "${modeLabel(it)}: ${modeHint(it)}" }.toTypedArray(), modes.indexOf(away.status.value.mode)) { d, i ->
                away.setMode(modes[i])
                d.dismiss()
                build()
            }
            .setNegativeButton("Close", null)
            .show()
    }

    private fun chooseIdle() {
        val options = listOf(2, 5, 10, 30)
        AlertDialog.Builder(this)
            .setTitle("Disconnect after")
            .setSingleChoiceItems(options.map { "$it minutes" }.toTypedArray(), options.indexOf(away.idleMinutes)) { d, i ->
                away.setIdleMinutes(options[i])
                d.dismiss()
                build()
            }
            .setNegativeButton("Close", null)
            .show()
    }

    private fun chooseDns() {
        val input = EditText(this).apply {
            setText(away.dnsOverride)
            isSingleLine = true
            hint = "e.g. 192.168.178.53"
        }
        AlertDialog.Builder(this)
            .setTitle("DNS through WireGuard")
            .setMessage("Leave empty for the configuration's DNS server (${away.defaultDns.ifBlank { "none" }}). Only needed when the server's address is a name, e.g. to use a Pi-hole.")
            .setView(input)
            .setPositiveButton("Save") { _, _ ->
                val err = away.setDns(input.text.toString())
                if (err != null) toast(err)
                build()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    // ---------- views ----------

    private fun section(title: String) = col.addView(text(title.uppercase(), 13f, color = ACCENT, bold = true).apply { setPadding(0, dp(22), 0, dp(4)) })

    private fun text(s: String, size: Float = 15f, color: Int = FG, bold: Boolean = false) = TextView(this).apply {
        text = s
        textSize = size
        setTextColor(color)
        if (bold) setTypeface(typeface, Typeface.BOLD)
        setPadding(0, dp(4), 0, dp(4))
    }

    private fun button(label: String, onClick: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        setOnClickListener { onClick() }
    }

    private fun toast(s: String) = Toast.makeText(this, s, Toast.LENGTH_LONG).show()

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

    companion object {
        private val BG = Color.parseColor("#16130F")
        private val FG = Color.parseColor("#EDE6DC")
        private val MUTED = Color.parseColor("#A89F93")
        private val ACCENT = Color.parseColor("#E8743B")
        private const val MAX_CONF = 16 * 1024

        fun modeLabel(m: TunnelMode) = when (m) {
            TunnelMode.AUTO -> "Automatic"
            TunnelMode.ALWAYS -> "Always"
            TunnelMode.OFF -> "Off"
        }

        fun modeHint(m: TunnelMode) = when (m) {
            TunnelMode.AUTO -> "directly at home, through WireGuard otherwise"
            TunnelMode.ALWAYS -> "through WireGuard also at home (for testing)"
            TunnelMode.OFF -> "directly only: away from home the server can't be reached"
        }

        fun bytes(n: Long): String = when {
            n >= 1L shl 30 -> "%.1f GB".format(n / (1L shl 30).toDouble())
            n >= 1L shl 20 -> "%.1f MB".format(n / (1L shl 20).toDouble())
            else -> "${n / 1024} KB"
        }

        private fun readLimited(s: java.io.InputStream): String {
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(4096)
            while (out.size() < MAX_CONF) {
                val n = s.read(buf, 0, minOf(buf.size, MAX_CONF - out.size()))
                if (n < 0) break
                out.write(buf, 0, n)
            }
            return out.toString(Charsets.UTF_8.name())
        }
    }
}
