package local.hearth.android

import android.content.ComponentName
import android.content.Context
import android.graphics.Bitmap
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.service.notification.NotificationListenerService
import android.util.Base64
import android.util.Log
import java.io.ByteArrayOutputStream

/**
 * Needed only so the user can grant "notification access": Android lets an app see other apps'
 * media sessions (what they play) only with it. Hearth reads nothing from notifications.
 */
class NowPlayingListener : NotificationListenerService()

/**
 * While the phone's audio is shared: follows the active media session (title, artist, album,
 * length, position, playing, the app, the cover) and hands Hearth's InputMeta JSON to [send] when
 * it changes and every 30 s; [stop] clears it. Without notification access it does nothing.
 */
class MediaWatch(
    private val ctx: Context,
    private val send: (String) -> Unit,
    /** Sessions of this package are skipped (Hearth's own controls); null: none. */
    private val skipPackage: String? = ctx.packageName,
) {
    private val main = Handler(Looper.getMainLooper())
    private val msm = ctx.getSystemService(MediaSessionManager::class.java)
    private val listener = ComponentName(ctx, NowPlayingListener::class.java)
    private var controllers: List<MediaController> = emptyList()
    private var last: MediaInfo? = null
    private var sentAt = 0L
    private var artKey: String? = null
    private var artB64: String? = null
    @Volatile private var running = false

    private val callback = object : MediaController.Callback() {
        override fun onMetadataChanged(metadata: MediaMetadata?) = update()
        override fun onPlaybackStateChanged(state: PlaybackState?) = update()
        override fun onSessionDestroyed() {
            main.post { refreshSessions() }
        }
    }
    private val sessionsChanged = MediaSessionManager.OnActiveSessionsChangedListener { main.post { refreshSessions() } }
    private val tick = object : Runnable {
        override fun run() {
            if (!running) return
            update()
            main.postDelayed(this, 5_000)
        }
    }

    fun start() = main.post {
        if (running) return@post
        running = true
        try {
            msm.addOnActiveSessionsChangedListener(sessionsChanged, listener, main)
        } catch (e: SecurityException) {
            Log.i(TAG, "no notification access: what the phone plays isn't shown")
            running = false
            return@post
        }
        refreshSessions()
        main.postDelayed(tick, 5_000)
    }

    fun stop() = main.post {
        if (!running) return@post
        running = false
        main.removeCallbacks(tick)
        runCatching { msm.removeOnActiveSessionsChangedListener(sessionsChanged) }
        controllers.forEach { runCatching { it.unregisterCallback(callback) } }
        controllers = emptyList()
        if (last != null) send(MediaInfo.CLEAR)
        last = null
    }

    private fun refreshSessions() {
        if (!running) return
        controllers.forEach { runCatching { it.unregisterCallback(callback) } }
        controllers = try {
            msm.getActiveSessions(listener).filter { it.packageName != skipPackage }
        } catch (e: SecurityException) {
            emptyList()
        }
        controllers.forEach { it.registerCallback(callback, main) }
        update()
    }

    /** The playing session, else the first one with a title. */
    private fun current(): MediaController? =
        controllers.firstOrNull { it.playbackState?.state == PlaybackState.STATE_PLAYING && title(it) != null }
            ?: controllers.firstOrNull { title(it) != null }

    private fun title(c: MediaController): String? =
        c.metadata?.let { it.getString(MediaMetadata.METADATA_KEY_TITLE) ?: it.getString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE) }?.takeIf { it.isNotBlank() }

    private fun update() {
        if (!running) return
        val c = current()
        val info = c?.let { info(it) }
        if (info == null) {
            if (last != null) send(MediaInfo.CLEAR)
            last = null
            return
        }
        val refresh = SystemClock.elapsedRealtime() - sentAt >= 30_000
        val jumped = last?.let { l ->
            val expected = (l.positionMs ?: 0) + if (l.playing) SystemClock.elapsedRealtime() - sentAt else 0
            info.positionMs != null && kotlin.math.abs(expected - info.positionMs) > 3_000
        } ?: false
        if (!info.sameAs(last) || jumped || refresh) {
            send(info.toJson())
            sentAt = SystemClock.elapsedRealtime()
            last = info
        }
    }

    private fun info(c: MediaController): MediaInfo? {
        val md = c.metadata ?: return null
        val title = title(c) ?: return null
        val artist = md.getString(MediaMetadata.METADATA_KEY_ARTIST) ?: md.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST)
            ?: md.getString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE) ?: ""
        val album = md.getString(MediaMetadata.METADATA_KEY_ALBUM) ?: ""
        val st = c.playbackState
        val playing = st?.state == PlaybackState.STATE_PLAYING
        val position = st?.let {
            if (it.position < 0) null
            else it.position + if (playing && it.lastPositionUpdateTime > 0) ((SystemClock.elapsedRealtime() - it.lastPositionUpdateTime) * it.playbackSpeed).toLong() else 0
        }
        val key = "$title\u0000$artist\u0000$album\u0000${c.packageName}"
        if (key != artKey) {
            artKey = key
            artB64 = cover(md)
        }
        return MediaInfo(
            title = title, artist = artist, album = album,
            durationMs = md.getLong(MediaMetadata.METADATA_KEY_DURATION).takeIf { it > 0 },
            positionMs = position, playing = playing, player = appName(c.packageName), artB64 = artB64,
        )
    }

    private fun appName(pkg: String): String = runCatching {
        val pm = ctx.packageManager
        pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
    }.getOrDefault(pkg)

    /** The cover, at most 512 px, as JPEG in base64 (well under the 512 KB the server takes). */
    private fun cover(md: MediaMetadata): String? {
        val bmp = md.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART) ?: md.getBitmap(MediaMetadata.METADATA_KEY_ART)
            ?: md.getBitmap(MediaMetadata.METADATA_KEY_DISPLAY_ICON) ?: return null
        return runCatching {
            val f = minOf(1f, 512f / maxOf(bmp.width, bmp.height))
            val scaled = if (f < 1f) Bitmap.createScaledBitmap(bmp, (bmp.width * f).toInt().coerceAtLeast(1), (bmp.height * f).toInt().coerceAtLeast(1), true) else bmp
            val out = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.JPEG, 85, out)
            out.toByteArray().takeIf { it.size <= 512 * 1024 }?.let { Base64.encodeToString(it, Base64.NO_WRAP) }
        }.getOrNull()
    }

    companion object {
        private const val TAG = "HearthMedia"

        /** Has the user granted notification access (needed to see other apps' media sessions)? */
        fun allowed(ctx: Context): Boolean =
            androidx.core.app.NotificationManagerCompat.getEnabledListenerPackages(ctx).contains(ctx.packageName)
    }
}
