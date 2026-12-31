package local.hearth.android

import android.annotation.SuppressLint
import android.content.ComponentName
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.webkit.JavascriptInterface
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.contract.ActivityResultContracts
import android.media.projection.MediaProjectionManager
import java.lang.ref.WeakReference
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.media3.common.C
import androidx.media3.common.DeviceInfo
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import kotlin.concurrent.thread
import org.json.JSONObject

/**
 * Shows Hearth's web interface; the native parts (media controls, later playback and audio
 * capture) live in services. Without a configured server it shows a setup screen first.
 */
@UnstableApi
class MainActivity : ComponentActivity() {
    private lateinit var root: FrameLayout
    private var web: WebView? = null
    private var controller: ListenableFuture<MediaController>? = null

    /** Android's "start recording or casting?" prompt for sharing the phone's audio. */
    private val captureConsent = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        val data = r.data
        if (r.resultCode == RESULT_OK && data != null) EndpointService.captureGranted(this, r.resultCode, data)
    }

    private fun launchCaptureConsent() {
        val mpm = getSystemService(MediaProjectionManager::class.java)
        // Audio sharing needs the whole device, not a single app: ask for that directly (Android 14+).
        val intent = if (Build.VERSION.SDK_INT >= 34) {
            mpm.createScreenCaptureIntent(android.media.projection.MediaProjectionConfig.createConfigForDefaultDisplay())
        } else {
            mpm.createScreenCaptureIntent()
        }
        captureConsent.launch(intent)
    }

    private var pendingCalibration: String? = null
    private val calibrationPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val id = pendingCalibration ?: return@registerForActivityResult
        pendingCalibration = null
        if (granted) startCalibration(id) else deliverCalibration(JSONObject().put("error", "microphone permission denied"))
    }

    private fun startCalibration(outputId: String) {
        thread(name = "calibration") { deliverCalibration(Calibrator.run(this, outputId)) }
    }

    /** Hand the result to the page (window.hearthCalibration). */
    private fun deliverCalibration(result: JSONObject) = runOnUiThread {
        web?.evaluateJavascript("window.hearthCalibration && window.hearthCalibration(${JSONObject.quote(result.toString())})", null)
    }

    // measuring with the phone's microphone (the Room correction plugin): recorded natively
    private var pendingRecording: Pair<Double, String>? = null
    private val micPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val (secs, id) = pendingRecording ?: return@registerForActivityResult
        pendingRecording = null
        if (granted) startRecording(secs, id) else deliverRecording(id, JSONObject().put("error", "microphone permission denied"))
    }

    private fun startRecording(seconds: Double, id: String) {
        thread(name = "mic-recording") { deliverRecording(id, MicRecorder.record(seconds)) }
    }

    /** Hand a recording to the page (window.hearthRecording(id, json)). */
    private fun deliverRecording(id: String, result: JSONObject) = runOnUiThread {
        web?.evaluateJavascript("window.hearthRecording && window.hearthRecording(${JSONObject.quote(id)}, ${JSONObject.quote(result.toString())})", null)
    }

    private val recordPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        Prefs.setCaptureEnabled(this, granted)
        EndpointService.sync(this)
    }

    override fun onResume() {
        super.onResume()
        visible = WeakReference(this)
    }

    override fun onPause() {
        if (visible?.get() === this) visible = null
        super.onPause()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.action == ACTION_REQUEST_CAPTURE) launchCaptureConsent()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        root = FrameLayout(this).apply { setBackgroundColor(BG) }
        setContentView(root)
        // Android 15 draws apps edge to edge: keep content clear of the status and navigation bars.
        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            WindowInsetsCompat.CONSUMED
        }
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val w = web
                if (w != null && w.canGoBack()) w.goBack() else finish()
            }
        })
        val server = Prefs.server(this)
        if (server == null) showSetup() else showWeb(server)
        if (intent?.action == ACTION_REQUEST_CAPTURE) launchCaptureConsent()
        PhonePlayback.listeners.add(phoneListener)
        DownloadService.listeners.add(offlineListener)
        AwayNet.get(this).listeners.add(awayListener)
    }

    /**
     * Is a newer app build on the server? (`/api/app`, from the APK it was built with.) On its
     * own once a day; `manual` (Settings → This device → Check for updates) at once, and the result goes
     * back to the page (`window.hearthUpdateResult({state, version})`: "available", "current"
     * or "failed").
     */
    private fun checkForUpdate(manual: Boolean = false) {
        val server = Prefs.server(this) ?: return
        val p = Prefs.of(this)
        val today = System.currentTimeMillis() / 86_400_000
        if (!manual) {
            if (p.getLong("update_checked", 0) == today) return
            p.edit().putLong("update_checked", today).apply()
        }
        val report = { state: String, version: String ->
            if (manual) runOnUiThread {
                val json = org.json.JSONObject().put("state", state).put("version", version).toString()
                web?.evaluateJavascript("window.hearthUpdateResult && window.hearthUpdateResult($json)", null)
            }
        }
        thread(name = "update-check") {
            val info = runCatching {
                val c = AwayNet.get(this).client()
                val req = okhttp3.Request.Builder().url("$server/api/app").apply {
                    Prefs.accessKey(this@MainActivity)?.let { header("Authorization", "Bearer $it") }
                }.build()
                c.newCall(req).execute().use { r -> if (r.isSuccessful) org.json.JSONObject(r.body!!.string()) else null }
            }.getOrNull()
            if (info == null) { report("failed", ""); return@thread }
            val mine = packageManager.getPackageInfo(packageName, 0).longVersionCode
            if (info.optLong("version_code") <= mine) { report("current", info.optString("version_name")); return@thread }
            report("available", info.optString("version_name"))
            runOnUiThread {
                android.app.AlertDialog.Builder(this)
                    .setTitle("Update available")
                    .setMessage("Hearth ${info.optString("version_name")} is available on your server. Download and install it?")
                    .setPositiveButton("Download") { _, _ -> runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(server + info.optString("url")))) } }
                    .setNegativeButton("Later", null)
                    .show()
            }
        }
    }

    override fun onStart() {
        super.onStart()
        checkForUpdate()
        // Binding a controller starts the media service, so the system controls appear.
        if (Prefs.server(this) != null) bindMediaService()
        // Speaker mode survives app restarts; make sure its service runs.
        if (Prefs.refreshAccessKey(this)) EndpointService.sync(this) else EndpointService.ensureRunning(this)
        // offline music: catch up on downloads (new playlist tracks, ones that stopped)
        if (Prefs.server(this) != null) DownloadService.start(this)
        // plays from the phone's own player, also those without the server
        PhonePlays.send(this)
    }

    /**
     * Volume keys while the app is open: for a zone played elsewhere they change that zone's
     * volume (works on every phone; in the background it depends on the phone's remote-volume
     * support). For the phone's own zone the system handles them as usual.
     */
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val up = event.keyCode == KeyEvent.KEYCODE_VOLUME_UP
        val down = event.keyCode == KeyEvent.KEYCODE_VOLUME_DOWN
        val c = controller?.takeIf { it.isDone }?.let { runCatching { it.get() }.getOrNull() }
        if ((up || down) && c != null && c.deviceInfo.playbackType == DeviceInfo.PLAYBACK_TYPE_REMOTE) {
            if (event.action == KeyEvent.ACTION_DOWN) {
                if (up) c.increaseDeviceVolume(C.VOLUME_FLAG_SHOW_UI) else c.decreaseDeviceVolume(C.VOLUME_FLAG_SHOW_UI)
            }
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    private fun bindMediaService() {
        if (controller != null) return
        val token = SessionToken(this, ComponentName(this, HearthMediaService::class.java))
        controller = MediaController.Builder(this, token).buildAsync()
    }

    override fun onStop() {
        controller?.let { MediaController.releaseFuture(it) }
        controller = null
        super.onStop()
    }

    override fun onDestroy() {
        PhonePlayback.listeners.remove(phoneListener)
        DownloadService.listeners.remove(offlineListener)
        AwayNet.get(this).listeners.remove(awayListener)
        web?.destroy()
        super.onDestroy()
    }

    // ---------- web interface ----------

    @SuppressLint("SetJavaScriptEnabled")
    private var shownServer: String? = null

    private fun showWeb(server: String) {
        shownServer = server
        val w = WebView(this).apply {
            setBackgroundColor(BG)
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.mediaPlaybackRequiresUserGesture = true
            addJavascriptInterface(Bridge(), "HearthApp")
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                    // Only the Hearth server loads inside the app; other links open in the browser.
                    if (sameOrigin(request.url, server)) return false
                    runCatching { startActivity(Intent(Intent.ACTION_VIEW, request.url)) }
                    return true
                }

                override fun onPageFinished(view: WebView, url: String?) {
                    // After a login in the page the key is in the cookie: pick it up for the services.
                    if (Prefs.refreshAccessKey(this@MainActivity)) EndpointService.sync(this@MainActivity)
                }

                override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                    if (request.isForMainFrame) showError(server, error.description?.toString() ?: "connection failed")
                }
            }
        }
        web?.destroy()
        web = w
        errorShown = false
        root.removeAllViews()
        root.addView(w, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        // access from away: the WebView's proxy for the server is in place before the first request
        AwayNet.get(this).whenWebReady { if (web === w) w.loadUrl("$server/") }
    }

    private fun sameOrigin(url: Uri, server: String): Boolean {
        val s = Uri.parse(server)
        val port = { u: Uri -> if (u.port != -1) u.port else if (u.scheme == "https") 443 else 80 }
        return url.scheme == s.scheme && url.host == s.host && port(url) == port(s)
    }

    /** Called from the web client (window.HearthApp). Runs on a binder thread. */
    inner class Bridge {
        @JavascriptInterface
        fun zoneSelected(id: String) {
            if (id.length in 1..64) Prefs.setZone(this@MainActivity, id)
        }

        @JavascriptInterface
        fun changeServer() = runOnUiThread { showSetup() }

        /** The web client logged in with the server's access key (now in the cookie). */
        @JavascriptInterface
        fun loggedIn() = runOnUiThread {
            // Persist the login cookie now (Android otherwise writes cookies to disk lazily).
            android.webkit.CookieManager.getInstance().flush()
            if (Prefs.refreshAccessKey(this@MainActivity)) EndpointService.sync(this@MainActivity)
        }

        /** Whether the app already has a device token for this server (see setDeviceToken). */
        /** Who is logged in (multi-user): "your song is up next" notifications are for them. */
        @JavascriptInterface
        fun setUser(id: Long) {
            if (id >= 0) Prefs.setUserId(this@MainActivity, id)
        }

        @JavascriptInterface
        fun upNextEnabled(): Boolean = Prefs.upNextEnabled(this@MainActivity)

        @JavascriptInterface
        fun setUpNext(on: Boolean) = Prefs.setUpNextEnabled(this@MainActivity, on)

        @JavascriptInterface
        fun hasDeviceToken(): Boolean = Prefs.deviceToken(this@MainActivity) != null

        /**
         * After someone logged in on a server with user accounts, the web client asks the server
         * for a device token for the app's own services and hands it over here.
         */
        @JavascriptInterface
        fun setDeviceToken(token: String) {
            if (token.length !in 32..128 || !token.all { it.isLetterOrDigit() }) return
            Prefs.setDeviceToken(this@MainActivity, token)
            runOnUiThread { EndpointService.sync(this@MainActivity) }
        }

        /** Settings → This device → Check for updates: look now (the answer comes back to the page). */
        @JavascriptInterface
        fun checkForUpdates() = runOnUiThread { checkForUpdate(manual = true) }

        @JavascriptInterface
        fun appVersion(): String = packageManager.getPackageInfo(packageName, 0).versionName ?: "?"

        /** Phone as a speaker (Hearth endpoint). */
        @JavascriptInterface
        fun speakerEnabled(): Boolean = Prefs.endpointEnabled(this@MainActivity)

        /** "speaker" (a zone of the server) or "phone" (its own player): never both. */
        @JavascriptInterface
        fun playbackMode(): String = Prefs.playbackMode(this@MainActivity)

        @JavascriptInterface
        fun setPlaybackMode(mode: String) = runOnUiThread {
            val c = this@MainActivity
            if (mode != Prefs.MODE_SPEAKER && mode != Prefs.MODE_PHONE || mode == Prefs.playbackMode(c)) return@runOnUiThread
            // the other one stops first: the phone's player, or the speaker connection
            if (mode == Prefs.MODE_SPEAKER) PhonePlayback.stop()
            Prefs.setPlaybackMode(c, mode)
            EndpointService.sync(c)
        }

        @JavascriptInterface
        fun speakerStatus(): String = if (Prefs.endpointEnabled(this@MainActivity)) Prefs.endpointStatus(this@MainActivity) else "off"

        @JavascriptInterface
        fun setSpeaker(on: Boolean) = runOnUiThread {
            // with its own player the phone isn't a speaker (the page offers the mode first)
            if (on && Prefs.playbackMode(this@MainActivity) != Prefs.MODE_SPEAKER) return@runOnUiThread
            if (on && Build.VERSION.SDK_INT >= 33 &&
                checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
            ) {
                // Only for the "available as a speaker" notification; the speaker works without it.
                requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
            }
            EndpointService.setEnabled(this@MainActivity, on)
        }

        @JavascriptInterface
        fun deviceName(): String = EndpointService.deviceName(this@MainActivity)

        /** Measure a speaker's delay with the microphone; the result arrives via window.hearthCalibration. */
        @JavascriptInterface
        fun calibrate(outputId: String) = runOnUiThread {
            if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) startCalibration(outputId)
            else { pendingCalibration = outputId; calibrationPermission.launch(Manifest.permission.RECORD_AUDIO) }
        }

        /** The page can record the microphone through the app (for measuring speakers). */
        @JavascriptInterface
        fun canRecord(): Boolean = true

        /**
         * Record the microphone for measuring (48 kHz mono, unprocessed), at most 40 s; the result
         * arrives via window.hearthRecording(id, json): {rate, samples (base64 16-bit LE)} or {error}.
         */
        @JavascriptInterface
        fun record(seconds: Double, id: String) = runOnUiThread {
            if (id.length !in 1..64 || !id.all { it.isLetterOrDigit() || it == '-' }) return@runOnUiThread
            if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) startRecording(seconds, id)
            else { pendingRecording = seconds to id; micPermission.launch(Manifest.permission.RECORD_AUDIO) }
        }

        /** Offer the phone's audio as a live input (needs the microphone permission for capture). */
        @JavascriptInterface
        fun captureEnabled(): Boolean = Prefs.captureEnabled(this@MainActivity)

        /** Show what the phone plays while sharing: on/off, and whether notification access is granted. */
        @JavascriptInterface
        fun mediaInfoEnabled(): Boolean = Prefs.mediaInfoEnabled(this@MainActivity)

        @JavascriptInterface
        fun setMediaInfo(on: Boolean) = Prefs.setMediaInfoEnabled(this@MainActivity, on)

        @JavascriptInterface
        fun mediaInfoAllowed(): Boolean = MediaWatch.allowed(this@MainActivity)

        /** Open Android's notification-access settings (the user switches Hearth on there). */
        @JavascriptInterface
        fun allowMediaInfo() = runOnUiThread {
            runCatching { startActivity(Intent(android.provider.Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)) }
        }

        @JavascriptInterface
        fun setCapture(on: Boolean) = runOnUiThread {
            if (on && checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                recordPermission.launch(Manifest.permission.RECORD_AUDIO)
            } else {
                Prefs.setCaptureEnabled(this@MainActivity, on)
                EndpointService.sync(this@MainActivity)
            }
        }

        // ---- playing on the phone itself (offline plan)

        /** The logged-in person's token for the phone's player and downloads (from POST /api/me/tokens). */
        @JavascriptInterface
        fun setUserToken(token: String) {
            if (token.length !in 32..128 || !token.all { it.isLetterOrDigit() }) return
            Prefs.setUserToken(this@MainActivity, token)
        }

        @JavascriptInterface
        fun hasUserToken(): Boolean = Prefs.userToken(this@MainActivity) != null

        /** Play these tracks (as `/api/offline/resolve` gives them) on the phone, from `start`. */
        @JavascriptInterface
        fun phonePlay(tracks: String, start: Int) {
            val list = PhoneTrack.parseList(tracks)
            if (list.isNotEmpty()) runOnUiThread { bindMediaService(); PhonePlayback.play(this@MainActivity, list, start) }
        }

        /** Add tracks to the phone's queue: after the playing one (`next`) or at the end. */
        @JavascriptInterface
        fun phoneAdd(tracks: String, next: Boolean) {
            val list = PhoneTrack.parseList(tracks)
            if (list.isNotEmpty()) runOnUiThread { bindMediaService(); PhonePlayback.add(this@MainActivity, list, next) }
        }

        @JavascriptInterface
        fun phoneControl(action: String, value: Double, text: String) = runOnUiThread { PhonePlayback.control(action, value.toLong(), text) }

        /** The phone player's state (JSON; also pushed to `window.hearthPhone(state)` on changes). */
        @JavascriptInterface
        fun phoneState(): String = PhonePlayback.stateJson

        /** Settings for the phone player and the downloads, with the space used (JSON). */
        @JavascriptInterface
        fun phoneSettings(): String = phoneSettingsJson().toString()

        @JavascriptInterface
        fun setPhoneSetting(name: String, value: String) {
            val c = this@MainActivity
            when (name) {
                "cache_mb" -> value.toLongOrNull()?.let { Prefs.setCacheMb(c, it) }
                "read_ahead" -> value.toIntOrNull()?.let { Prefs.setReadAhead(c, it) }
                "wifi_only" -> { Prefs.setWifiOnly(c, value == "true"); DownloadService.start(c) }
                "clear_cache" -> Thread { PhoneCache.clear(c) }.start()
            }
        }

        /** Keep albums and playlists offline: `resolved` is `/api/offline/resolve`'s answer. */
        @JavascriptInterface
        fun offlineAdd(resolved: String) {
            val items = runCatching { OfflineItem.fromResolve(JSONObject(resolved), System.currentTimeMillis()) }.getOrDefault(emptyList())
            if (items.isEmpty()) return
            Thread {
                items.forEach { OfflineStore.put(this@MainActivity, it) }
                runOnUiThread { DownloadService.start(this@MainActivity); pushOffline() }
            }.start()
        }

        @JavascriptInterface
        fun offlineRemove(kind: String, id: Long) = Thread {
            OfflineStore.remove(this@MainActivity, kind, id)
            runOnUiThread { pushOffline() }
        }.start()

        @JavascriptInterface
        fun offlineRemoveAll() = Thread {
            OfflineStore.removeAll(this@MainActivity)
            runOnUiThread { pushOffline() }
        }.start()

        /** What is kept offline, with how far each download is (JSON). */
        @JavascriptInterface
        fun offlineState(): String = offlineJson().toString()

        /** Access from away (WireGuard): how the app reaches the server now (JSON, see AwayNet.statusJson). */
        @JavascriptInterface
        fun awayStatus(): String = AwayNet.get(this@MainActivity).statusJson().toString()

        /** The phone's own speaker output (`ep:<id>`) while it is a speaker, else empty: its zone never asks "not at home". */
        @JavascriptInterface
        fun speakerOutputId(): String = if (Prefs.endpointEnabled(this@MainActivity)) EndpointService.outputId(this@MainActivity) else ""

        /** The native settings for access from away (import, mode, idle time, DNS). */
        @JavascriptInterface
        fun openAway() = runOnUiThread { startActivity(Intent(this@MainActivity, AwayActivity::class.java)) }

        /** The native list of offline music (also shown when the server can't be reached). */
        @JavascriptInterface
        fun showOffline() = runOnUiThread { startActivity(Intent(this@MainActivity, OfflineActivity::class.java)) }
    }

    private fun phoneSettingsJson(): JSONObject = JSONObject()
        .put("cache_mb", Prefs.cacheMb(this))
        .put("read_ahead", Prefs.readAhead(this))
        .put("wifi_only", Prefs.wifiOnly(this))
        .put("cache_used", PhoneCache.usedBytes(this))
        .put("offline_used", OfflineStore.usedBytes(this))
        .put("token", Prefs.userToken(this) != null)

    private fun offlineJson(): JSONObject {
        val items = org.json.JSONArray()
        for (i in OfflineStore.items(this)) {
            val (have, all) = OfflineStore.progress(this, i)
            items.put(JSONObject().put("kind", i.kind).put("id", i.id).put("title", i.title).put("subtitle", i.subtitle)
                .put("have", have).put("tracks", all).put("bytes", i.tracks.sumOf { it.size }))
        }
        return JSONObject().put("items", items).put("downloading", DownloadService.status).put("wifi_only", Prefs.wifiOnly(this))
    }

    private var lastPhone = ""

    private fun pushPhone() {
        val s = PhonePlayback.stateJson
        if (s == lastPhone) return
        lastPhone = s
        web?.evaluateJavascript("window.hearthPhone && window.hearthPhone($s)", null)
    }

    /** The downloads changed (an item added, a track done): tell the page. */
    fun pushOffline() {
        web?.evaluateJavascript("window.hearthOffline && window.hearthOffline(${offlineJson()})", null)
    }

    private val phoneListener = { pushPhone() }
    private val offlineListener = { pushOffline() }
    private var lastAway = ""

    /** The route changed (access from away): tell the page; on the error page, try again once reachable. */
    private val awayListener = {
        val away = AwayNet.get(this)
        val j = away.statusJson()
        val s = j.toString()
        if (s != lastAway) {
            lastAway = s
            web?.evaluateJavascript("window.hearthAway && window.hearthAway($s)", null)
            errorStatus?.text = awayLine(j)
        }
        val route = j.optString("route")
        val server = Prefs.server(this)
        val became = route != lastRoute
        if (route != "checking") lastRoute = route
        // the app moved to the address its access reaches
        if (server != null && web != null && shownServer != null && server != shownServer) showWeb(server)
        if (became && errorShown && server != null && (route == "direct" || route == "tunnel")) showWeb(server)
    }
    private var lastRoute = ""

    private fun awayLine(j: JSONObject): String =
        "Access from away: ${j.optString("label")}" + (j.optString("detail").takeIf { it.isNotEmpty() && it != "null" }?.let { " · $it" } ?: "")

    // ---------- setup and errors ----------

    private fun page(build: LinearLayout.() -> Unit) {
        web?.destroy()
        web = null
        errorShown = false
        errorStatus = null
        val col = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(24), dp(32), dp(24), dp(24))
            build()
        }
        root.removeAllViews()
        root.addView(ScrollView(this).apply { addView(col) })
    }

    private fun text(s: String, size: Float = 15f, color: Int = FG, bold: Boolean = false) = TextView(this).apply {
        text = s
        textSize = size
        setTextColor(color)
        if (bold) setTypeface(typeface, android.graphics.Typeface.BOLD)
        setPadding(0, dp(6), 0, dp(6))
    }

    private fun button(label: String, onClick: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        setOnClickListener { onClick() }
    }

    private fun showSetup() {
        page {
            addView(text("Connect to Hearth", 24f, bold = true))
            addView(text("Hearth servers on this network:", color = MUTED))
            val list = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
            val spinner = ProgressBar(context)
            addView(spinner)
            addView(list)
            addView(text("Or enter the address (host or host:port):", color = MUTED).apply { setPadding(0, dp(24), 0, dp(6)) })
            val input = EditText(context).apply {
                hint = "192.168.1.10:9330"
                setText(Prefs.server(context)?.removePrefix("http://") ?: "")
                setTextColor(FG)
                setHintTextColor(MUTED)
                isSingleLine = true
                imeOptions = EditorInfo.IME_ACTION_GO
            }
            addView(input)
            val status = text("", color = MUTED)
            val connect = button("Connect") { tryServer(input.text.toString(), status) }
            input.setOnEditorActionListener { _, _, _ -> connect.performClick(); true }
            addView(connect)
            addView(status)
            addView(button("Access from away (WireGuard)…") { startActivity(Intent(this@MainActivity, AwayActivity::class.java)) })
            thread(name = "discovery") {
                val found = runCatching { Discovery.search() }.getOrDefault(emptyList())
                runOnUiThread {
                    spinner.visibility = View.GONE
                    if (found.isEmpty()) list.addView(text("None found. Is the server running and this phone on the same network?", color = MUTED))
                    for (s in found) list.addView(button("${s.name}  ·  ${s.url.removePrefix("http://")}") { tryServer(s.url, status, s.endpointPort) })
                }
            }
        }
    }

    private fun tryServer(input: String, status: TextView, endpointPort: Int = 9331) {
        val url = Prefs.normalize(input) ?: run { status.text = "Enter an address."; return }
        status.text = "Checking $url …"
        thread(name = "probe") {
            val away = AwayNet.get(this)
            // directly, else through WireGuard when set up (setting up a server while away)
            val id = HearthClient.probe(url) ?: away.probeThroughTunnel(url)
            runOnUiThread {
                if (id == null) {
                    status.text = "No Hearth server answered at $url."
                } else {
                    val changed = Prefs.server(this) != url
                    Prefs.setServer(this, url)
                    if (changed || Prefs.serverId(this) == null) Prefs.setServerId(this, id.ifEmpty { null })
                    away.sync()
                    Prefs.setEndpointPort(this, endpointPort)
                    // A running speaker connection belongs to the old server: restart it.
                    if (changed) EndpointService.sync(this)
                    bindMediaService()
                    showWeb(url)
                }
            }
        }
    }

    private var offlineShown = false
    private var errorShown = false
    private var errorStatus: TextView? = null

    private fun showError(server: String, why: String) {
        // on the go without the server: straight to the offline music, once per start
        val ownPlayer = Prefs.playbackMode(this) == Prefs.MODE_PHONE
        if (ownPlayer && !offlineShown && OfflineStore.items(this).isNotEmpty() && !PhonePlayback.active) {
            offlineShown = true
            startActivity(Intent(this, OfflineActivity::class.java))
        }
        page {
            gravity = Gravity.CENTER_HORIZONTAL
            addView(text("Can't reach Hearth", 22f, bold = true))
            addView(text("$server\n$why", color = MUTED))
            // access from away: how the app tries to reach the server (it reloads by itself once it can)
            val away = AwayNet.get(this@MainActivity)
            errorStatus = if (away.configured) text(awayLine(away.statusJson()), color = MUTED).also { addView(it) } else null
            // the music kept on the phone plays without the server (offline plan)
            if (ownPlayer && (OfflineStore.items(this@MainActivity).isNotEmpty() || PhonePlayback.active)) {
                addView(button("Offline music") { startActivity(Intent(this@MainActivity, OfflineActivity::class.java)) })
            }
            addView(button("Try again") { AwayNet.get(this@MainActivity).net.recheck("try again"); showWeb(server) })
            addView(button("Access from away (WireGuard)…") { startActivity(Intent(this@MainActivity, AwayActivity::class.java)) })
            addView(button("Change server") { showSetup() })
        }
        errorShown = true
    }

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

    companion object {
        const val ACTION_REQUEST_CAPTURE = "local.hearth.android.REQUEST_CAPTURE"
        @Volatile private var visible: WeakReference<MainActivity>? = null

        /** Show the capture prompt now if the app is on screen; false otherwise. */
        fun requestCaptureConsent(): Boolean {
            val a = visible?.get() ?: return false
            a.runOnUiThread { a.launchCaptureConsent() }
            return true
        }

        private val BG = Color.parseColor("#16130F")
        private val FG = Color.parseColor("#EDE6DC")
        private val MUTED = Color.parseColor("#A89F93")
    }
}
