package local.hearth.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.provider.Settings
import android.util.Log
import java.util.UUID

/**
 * Keeps the phone available as a Hearth speaker: a foreground service holding the endpoint
 * connection (and a Wi-Fi lock so streaming doesn't stutter when the screen is off).
 */
class EndpointService : Service() {
    private var client: EndpointClient? = null
    private var wifiLock: WifiManager.WifiLock? = null
    @Volatile private var stopping = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            Prefs.setEndpointEnabled(this, false)
            stopSelf()
            return START_NOT_STICKY
        }
        startForeground(NOTIFICATION_ID, notification("Connecting…"), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
        if (client == null) start()
        return START_STICKY
    }

    private fun start() {
        val server = Prefs.server(this)?.let(Uri::parse)
        val host = server?.host
        if (host == null) {
            stopSelf()
            return
        }
        val player = SyncedPlayer(this)
        val c = EndpointClient(host, Prefs.endpointPort(this), endpointId(this), deviceName(this), player) { status ->
            Prefs.setEndpointStatus(this, status)
            if (stopping) return@EndpointClient
            getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(
                when (status) {
                    "connected" -> "Available as a speaker in Hearth"
                    "connecting" -> "Connecting to Hearth…"
                    else -> "Off"
                },
            ))
        }
        player.offsetNs = { c.offsetNs.get() }
        client = c
        wifiLock = getSystemService(WifiManager::class.java)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "hearth:endpoint")
            .also { it.setReferenceCounted(false); it.acquire() }
        c.start()
        Log.i(TAG, "endpoint started for $host")
    }

    override fun onDestroy() {
        stopping = true
        client?.stop()
        client = null
        getSystemService(NotificationManager::class.java).cancel(NOTIFICATION_ID)
        wifiLock?.release()
        Prefs.setEndpointStatus(this, "off")
        super.onDestroy()
    }

    private fun notification(text: String): Notification {
        val nm = getSystemService(NotificationManager::class.java)
        if (nm.getNotificationChannel(CHANNEL) == null) {
            nm.createNotificationChannel(NotificationChannel(CHANNEL, "Phone as speaker", NotificationManager.IMPORTANCE_LOW).apply {
                description = "Shown while this phone can play audio from Hearth"
                setShowBadge(false)
            })
        }
        val open = PendingIntent.getActivity(this, 1, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 2, Intent(this, EndpointService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_flame)
            .setContentTitle("${deviceName(this)} · Hearth speaker")
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Turn off", stop).build())
            .build()
    }

    companion object {
        private const val TAG = "HearthEndpointService"
        private const val CHANNEL = "endpoint"
        private const val NOTIFICATION_ID = 2001
        const val ACTION_STOP = "local.hearth.android.STOP_ENDPOINT"

        fun setEnabled(ctx: Context, on: Boolean) {
            Prefs.setEndpointEnabled(ctx, on)
            val i = Intent(ctx, EndpointService::class.java)
            if (on) ctx.startForegroundService(i) else ctx.stopService(i)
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
