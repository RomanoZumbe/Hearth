package local.hearth.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import androidx.media3.common.util.UnstableApi
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.CopyOnWriteArraySet
import kotlin.concurrent.thread

/**
 * Downloads what is kept offline (offline plan), in a foreground service: first the albums and
 * playlists are brought up to date (a playlist's new tracks, files changed on the server), then
 * every missing file is fetched, resuming a partial one, and the covers. By default only on
 * Wi-Fi; without it, or without the server, it stops and tries again the next time the app
 * opens or something is added.
 */
@UnstableApi
class DownloadService : Service() {
    @Volatile private var running = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        startForegroundCompat(notification("Preparing downloads…", 0, 0))
        if (!running) {
            running = true
            thread(name = "hearth-downloads") {
                try { work() } catch (e: Exception) { Log.w(TAG, "downloads", e); set("error", 0, 0, e.message ?: "") }
                running = false
                Handler(Looper.getMainLooper()).post { stopForeground(STOP_FOREGROUND_REMOVE); stopSelf() }
            }
        }
        return START_NOT_STICKY
    }

    private fun startForegroundCompat(n: Notification) {
        if (Build.VERSION.SDK_INT >= 29) startForeground(NOTE_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        else startForeground(NOTE_ID, n)
    }

    private fun work() {
        val server = Prefs.server(this) ?: return set("idle", 0, 0)
        if (OfflineStore.items(this).isEmpty()) return set("idle", 0, 0)
        if (Prefs.wifiOnly(this) && !unmetered()) return set("waiting_wifi", 0, 0)
        val http = PhoneCache.http(this)
        // up to date with the server first (new playlist tracks, changed files)
        refresh(server, http)
        val tracks = OfflineStore.tracks(this)
        val missing = tracks.filter { OfflineStore.file(this, it) == null }
        var done = 0
        for (t in missing) {
            if (Prefs.wifiOnly(this) && !unmetered()) return set("waiting_wifi", done, missing.size)
            set("downloading", done, missing.size, t.title)
            when (val r = fetchTrack(server, http, t)) {
                null -> { done++; main { PhonePlayback.refreshSources() } }
                "login" -> return set("login", done, missing.size)
                else -> return set("offline", done, missing.size, r)
            }
        }
        for (album in OfflineStore.items(this).flatMap { i -> i.tracks.map { it.albumId } + i.coverAlbum }.toSet()) {
            if (album <= 0 || OfflineStore.cover(this, album) != null) continue
            runCatching {
                http.newCall(Request.Builder().url("$server/api/albums/$album/art").build()).execute().use { r ->
                    if (r.isSuccessful) r.body?.bytes()?.let { OfflineStore.coverTarget(this, album).writeBytes(it) }
                }
            }
        }
        set("done", done, missing.size)
    }

    /** Ask the server for the items' current tracks; keep the old ones when it can't be reached. */
    private fun refresh(server: String, http: okhttp3.OkHttpClient) {
        val items = OfflineStore.items(this)
        val body = JSONObject()
            .put("albums", JSONArray(items.filter { it.kind == "album" }.map { it.id }))
            .put("playlists", JSONArray(items.filter { it.kind == "playlist" }.map { it.id }))
        val r = runCatching {
            http.newCall(Request.Builder().url("$server/api/offline/resolve").post(body.toString().toRequestBody("application/json".toMediaType())).build())
                .execute().use { if (it.isSuccessful) JSONObject(it.body!!.string()) else null }
        }.getOrNull() ?: return
        val now = System.currentTimeMillis()
        val fresh = OfflineItem.fromResolve(r, now).associateBy { it.key }
        for (old in items) {
            val f = fresh[old.key] ?: continue // gone on the server or not visible: keep what is there
            if (f.tracks != old.tracks || f.title != old.title) OfflineStore.put(this, f.copy(added = old.added))
        }
    }

    /** null when done; "login" when the server refuses; otherwise why it stopped. */
    private fun fetchTrack(server: String, http: okhttp3.OkHttpClient, t: PhoneTrack): String? {
        val target = OfflineStore.target(this, t)
        val part = File(target.path + ".part")
        var attempt = 0
        while (true) {
            val have = if (part.isFile) part.length() else 0L
            val req = Request.Builder().url("$server/api/tracks/${t.id}/file").apply { if (have > 0) header("Range", "bytes=$have-") }.build()
            try {
                http.newCall(req).execute().use { r ->
                    if (r.code == 401 || r.code == 403) return "login"
                    if (r.code == 404) return null.also { Log.w(TAG, "track ${t.id} is gone on the server") }
                    if (!r.isSuccessful) throw java.io.IOException("HTTP ${r.code}")
                    val append = r.code == 206 && have > 0
                    FileOutputStream(part, append).use { out -> r.body!!.byteStream().copyTo(out, 64 * 1024) }
                }
                if (t.size > 0 && part.length() != t.size) {
                    // a changed file or a broken resume: start over once
                    if (part.length() > t.size || attempt > 0) part.delete()
                    if (++attempt > 2) return "size mismatch"
                    continue
                }
                part.renameTo(target)
                return null
            } catch (e: java.io.IOException) {
                if (++attempt > 3) return e.message ?: "network error"
                Thread.sleep(2000L * attempt)
            }
        }
    }

    private fun unmetered(): Boolean {
        val cm = getSystemService(ConnectivityManager::class.java) ?: return false
        val caps = cm.getNetworkCapabilities(cm.activeNetwork) ?: return false
        return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
    }

    private fun set(state: String, done: Int, total: Int, detail: String = "") {
        status = JSONObject().put("state", state).put("done", done).put("total", total).put("detail", detail)
        val text = when (state) {
            "downloading" -> "Downloading ${done + 1} of $total: $detail"
            else -> null
        }
        if (text != null) getSystemService(NotificationManager::class.java)?.notify(NOTE_ID, notification(text, done, total))
        main { listeners.forEach { runCatching { it() } } }
    }

    private fun main(f: () -> Unit) = Handler(Looper.getMainLooper()).post(f)

    private fun notification(text: String, done: Int, total: Int): Notification {
        val nm = getSystemService(NotificationManager::class.java)
        nm?.createNotificationChannel(NotificationChannel(CHANNEL, "Offline downloads", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(this, 2, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle("Hearth offline music")
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .apply { if (total > 0) setProgress(total, done, false) }
            .build()
    }

    companion object {
        private const val TAG = "HearthDownloads"
        private const val CHANNEL = "downloads"
        private const val NOTE_ID = 7

        /** {state: idle|downloading|waiting_wifi|offline|login|done|error, done, total, detail}. */
        @Volatile var status: JSONObject = JSONObject().put("state", "idle")
            private set

        /** Told on the main thread after each step. */
        val listeners = CopyOnWriteArraySet<() -> Unit>()

        /** Bring the downloads up to date (from the app in the foreground). */
        fun start(ctx: Context) {
            if (OfflineStore.items(ctx).isEmpty()) return
            runCatching { ctx.startForegroundService(Intent(ctx, DownloadService::class.java)) }
        }
    }
}
