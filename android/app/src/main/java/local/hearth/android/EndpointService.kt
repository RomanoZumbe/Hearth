package local.hearth.android

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.provider.Settings
import android.util.Log
import java.util.UUID

/**
 * The phone's connection to Hearth as an endpoint, in a foreground service:
 * - as a speaker: plays the server's stream ([SyncedPlayer]),
 * - as a live input: when a zone plays "<phone> system audio", records what the phone plays
 *   ([PhoneCapture]) after the user agrees to Android's capture prompt, and stops with it.
 */
class EndpointService : Service() {
    private var client: EndpointClient? = null
    private var wifiLock: WifiManager.WifiLock? = null
    @Volatile private var stopping = false
    private val main = Handler(Looper.getMainLooper())

    private var projection: MediaProjection? = null
    private var capture: PhoneCapture? = null
    /** What the phone plays, reported while its audio is shared (needs notification access). */
    private var media: MediaWatch? = null
    /** The server asked for audio (rate, channels) and is waiting for it. */
    private var wanted: Pair<Int, Int>? = null
    private var status = "connecting"

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                Prefs.setEndpointEnabled(this, false)
                Prefs.setCaptureEnabled(this, false)
                stopSelf()
                return START_NOT_STICKY
            }
            ACTION_CAPTURE_GRANTED -> {
                val code = intent.getIntExtra(EXTRA_CODE, Activity.RESULT_CANCELED)
                @Suppress("DEPRECATION")
                val data: Intent? = intent.getParcelableExtra(EXTRA_DATA)
                // Android requires the media-projection service type *before* the projection is created.
                goForeground(projectionType = true)
                if (client == null) start()
                if (data != null) startProjection(code, data)
                return START_STICKY
            }
        }
        goForeground(projectionType = projection != null)
        if (client == null) start()
        return START_STICKY
    }

    private fun goForeground(projectionType: Boolean) {
        var type = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
        if (projectionType) type = type or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        startForeground(NOTIFICATION_ID, notification(), type)
    }

    private fun start() {
        val host = Prefs.server(this)?.let(Uri::parse)?.host
        if (host == null || !(Prefs.endpointEnabled(this) || Prefs.captureEnabled(this))) {
            stopSelf()
            return
        }
        Prefs.captureIncludeSelf = Prefs.of(this).getBoolean("capture_include_self", false) // test hook
        val player = SyncedPlayer(this)
        val c = EndpointClient(
            host, Prefs.endpointPort(this), endpointId(this), deviceName(this), Prefs.accessKey(this), player,
            playback = Prefs.endpointEnabled(this),
            capture = Prefs.captureEnabled(this),
            onStatus = { s -> main.post { status = s; Prefs.setEndpointStatus(this, s); refresh() } },
            onCaptureStart = { rate, ch -> main.post { onCaptureStart(rate, ch) } },
            onCaptureStop = { main.post { onCaptureStop() } },
            sockets = AwayNet.get(this).socketFactory,
            resolve = { AwayNet.get(this).dns.lookup(it).first() },
        )
        player.offsetNs = { c.offsetNs.get() }
        client = c
        wifiLock = getSystemService(WifiManager::class.java)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "hearth:endpoint")
            .also { it.setReferenceCounted(false); it.acquire() }
        c.start()
        Log.i(TAG, "endpoint started for $host (speaker ${Prefs.endpointEnabled(this)}, share audio ${Prefs.captureEnabled(this)})")
    }

    // ---------- phone audio → Hearth ----------

    private fun onCaptureStart(rate: Int, channels: Int) {
        wanted = rate to channels
        if (projection != null) beginCapture() else askForConsent()
        refresh()
    }

    private fun onCaptureStop() {
        wanted = null
        endCapture()
        getSystemService(NotificationManager::class.java).cancel(CONSENT_ID)
        refresh()
    }

    /** Android's capture prompt needs an activity: open it directly, or via a notification. */
    private fun askForConsent() {
        if (MainActivity.requestCaptureConsent()) return
        val nm = getSystemService(NotificationManager::class.java)
        ensureChannel(nm, ALERT_CHANNEL, "Sharing requests", NotificationManager.IMPORTANCE_HIGH)
        val open = PendingIntent.getActivity(
            this, 3, Intent(this, MainActivity::class.java).setAction(MainActivity.ACTION_REQUEST_CAPTURE),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        nm.notify(CONSENT_ID, Notification.Builder(this, ALERT_CHANNEL)
            .setSmallIcon(R.drawable.ic_flame)
            .setContentTitle("Hearth wants to play this phone's audio")
            .setContentText("Tap to allow sharing what this phone plays")
            .setContentIntent(open)
            .setAutoCancel(true)
            .build())
    }

    private fun startProjection(code: Int, data: Intent) {
        getSystemService(NotificationManager::class.java).cancel(CONSENT_ID)
        val p = runCatching { getSystemService(MediaProjectionManager::class.java).getMediaProjection(code, data) }
            .onFailure { Log.w(TAG, "no media projection: $it") }.getOrNull() ?: return
        p.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() {
                main.post {
                    // Ended from the system UI (e.g. the "stop sharing" chip).
                    if (projection === p) {
                        projection = null
                        endCapture()
                        goForeground(projectionType = false)
                        refresh()
                    }
                }
            }
        }, main)
        projection = p
        if (wanted != null) beginCapture() else stopProjectionLater()
        refresh()
    }

    private fun beginCapture() {
        val (rate, ch) = wanted ?: return
        val p = projection ?: return
        if (capture != null) return
        val c = client ?: return
        capture = runCatching { PhoneCapture(p, rate, ch) { buf, n -> c.sendCapture(buf, n) } }
            .onFailure { Log.w(TAG, "capture failed: $it") }.getOrNull()
        if (capture != null && Prefs.mediaInfoEnabled(this)) media = MediaWatch(this, { json -> c.sendMeta(json) }).also { it.start() }
    }

    private fun endCapture() {
        media?.stop()
        media = null
        capture?.stop()
        capture = null
        stopProjectionLater()
    }

    /** Give the projection up shortly after capture ends (privacy; Android asks again next time). */
    private fun stopProjectionLater() {
        main.postDelayed({
            if (capture == null && wanted == null) {
                projection?.let { p -> projection = null; runCatching { p.stop() } }
                if (!stopping) goForeground(projectionType = false)
                refresh()
            }
        }, 3000)
    }

    // ---------- lifecycle & notification ----------

    override fun onDestroy() {
        stopping = true
        main.removeCallbacksAndMessages(null)
        media?.stop()
        media = null
        capture?.stop()
        capture = null
        projection?.stop()
        projection = null
        client?.stop()
        client = null
        wifiLock?.release()
        val nm = getSystemService(NotificationManager::class.java)
        nm.cancel(NOTIFICATION_ID)
        nm.cancel(CONSENT_ID)
        Prefs.setEndpointStatus(this, "off")
        super.onDestroy()
    }

    private fun refresh() {
        if (stopping) return
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification())
    }

    private fun ensureChannel(nm: NotificationManager, id: String, name: String, importance: Int) {
        if (nm.getNotificationChannel(id) == null) nm.createNotificationChannel(NotificationChannel(id, name, importance).apply { setShowBadge(false) })
    }

    private fun notification(): Notification {
        val nm = getSystemService(NotificationManager::class.java)
        ensureChannel(nm, CHANNEL, "Hearth connection", NotificationManager.IMPORTANCE_LOW)
        val speaker = Prefs.endpointEnabled(this)
        val text = when {
            capture != null -> "Sharing this phone's audio with Hearth"
            wanted != null -> "Waiting for permission to share this phone's audio"
            status == "connected" && speaker -> "Available as a speaker in Hearth"
            status == "connected" -> "This phone's audio can be played in Hearth"
            else -> "Connecting to Hearth…"
        }
        val open = PendingIntent.getActivity(this, 1, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 2, Intent(this, EndpointService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_flame)
            .setContentTitle(if (speaker) "${deviceName(this)} · Hearth speaker" else "${deviceName(this)} · Hearth")
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Turn off", stop).build())
            .build()
    }

    companion object {
        private const val TAG = "HearthEndpointService"
        private const val CHANNEL = "endpoint"
        private const val ALERT_CHANNEL = "capture-requests"
        private const val NOTIFICATION_ID = 2001
        private const val CONSENT_ID = 2002
        const val ACTION_STOP = "local.hearth.android.STOP_ENDPOINT"
        const val ACTION_CAPTURE_GRANTED = "local.hearth.android.CAPTURE_GRANTED"
        const val EXTRA_CODE = "code"
        const val EXTRA_DATA = "data"

        /** (Re)start or stop the service after the speaker/share settings changed. */
        fun sync(ctx: Context) {
            val i = Intent(ctx, EndpointService::class.java)
            ctx.stopService(i)
            if (Prefs.server(ctx) != null && (Prefs.endpointEnabled(ctx) || Prefs.captureEnabled(ctx))) ctx.startForegroundService(i)
        }

        fun ensureRunning(ctx: Context) {
            if (Prefs.server(ctx) != null && (Prefs.endpointEnabled(ctx) || Prefs.captureEnabled(ctx))) {
                ctx.startForegroundService(Intent(ctx, EndpointService::class.java))
            }
        }

        fun setEnabled(ctx: Context, on: Boolean) {
            Prefs.setEndpointEnabled(ctx, on)
            sync(ctx)
        }

        fun captureGranted(ctx: Context, code: Int, data: Intent) {
            ctx.startForegroundService(Intent(ctx, EndpointService::class.java)
                .setAction(ACTION_CAPTURE_GRANTED).putExtra(EXTRA_CODE, code).putExtra(EXTRA_DATA, data))
        }

        /** Stable id for this installation; the server keys the output (and its settings) by it. */
        fun endpointId(ctx: Context): String {
            val p = Prefs.of(ctx)
            return p.getString("endpoint_id", null) ?: ("android-" + UUID.randomUUID().toString().take(8)).also {
                p.edit().putString("endpoint_id", it).apply()
            }
        }

        /** Output id the server gives this phone ("ep:" + id). */
        fun outputId(ctx: Context) = "ep:" + endpointId(ctx)

        fun deviceName(ctx: Context): String =
            Settings.Global.getString(ctx.contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() }
                ?: "${Build.MANUFACTURER.replaceFirstChar { it.uppercase() }} ${Build.MODEL}"
    }
}
