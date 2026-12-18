package local.hearth.android

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.cache.CacheWriter
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/**
 * Playing on the phone itself (offline plan): an ExoPlayer with its own queue of library tracks.
 * It plays the downloaded file when there is one, else the server's original file through the
 * read-ahead cache; the playing track and the next ones are loaded completely ahead, so a dead
 * spot on the go passes unheard. Network errors are retried until the connection is back.
 *
 * One per app process; used on the main thread. The media session ([HearthMediaService]) shows
 * it instead of the zone while it has a queue.
 */
@UnstableApi
object PhonePlayback {
    private const val TAG = "HearthPhone"
    private var exo: ExoPlayer? = null
    private lateinit var app: Context
    private val main = Handler(Looper.getMainLooper())

    /** Told on the main thread when the state changes (the web app's player bar, the offline view). */
    val listeners = CopyOnWriteArraySet<() -> Unit>()
    /** The media session: whether the phone player has a queue (it then shows this player). */
    var onActive: ((Boolean) -> Unit)? = null

    /** The state for the web app, refreshed on the main thread (read from any thread). */
    @Volatile var stateJson: String = JSONObject().put("active", false).toString()
        private set

    private val prefetch = Executors.newSingleThreadExecutor { r -> Thread(r, "hearth-readahead").apply { isDaemon = true } }
    private val prefetchGen = AtomicInteger()
    @Volatile private var writer: CacheWriter? = null
    @Volatile private var lastError: String? = null

    val active: Boolean get() = (exo?.mediaItemCount ?: 0) > 0

    fun player(ctx: Context): ExoPlayer {
        exo?.let { return it }
        app = ctx.applicationContext
        val errors = object : DefaultLoadErrorHandlingPolicy() {
            // on the go the connection comes back: keep trying (not for answers like 404 or 403)
            override fun getMinimumLoadableRetryCount(dataType: Int) = Int.MAX_VALUE
            override fun getRetryDelayMsFor(info: LoadErrorHandlingPolicy.LoadErrorInfo): Long {
                val e = info.exception
                if (e is HttpDataSource.InvalidResponseCodeException && e.responseCode in 400..499) return C.TIME_UNSET
                return (info.errorCount * 1000L).coerceAtMost(5000L)
            }
        }
        val p = ExoPlayer.Builder(app)
            .setMediaSourceFactory(DefaultMediaSourceFactory(PhoneCache.forPlayer(app)).setLoadErrorHandlingPolicy(errors))
            .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(), true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()
        p.addListener(object : Player.Listener {
            override fun onEvents(player: Player, events: Player.Events) {
                heard()
                if (events.containsAny(Player.EVENT_MEDIA_ITEM_TRANSITION, Player.EVENT_TIMELINE_CHANGED)) startPlay(events.contains(Player.EVENT_MEDIA_ITEM_TRANSITION))
                if (events.containsAny(Player.EVENT_MEDIA_ITEM_TRANSITION, Player.EVENT_TIMELINE_CHANGED, Player.EVENT_SHUFFLE_MODE_ENABLED_CHANGED, Player.EVENT_REPEAT_MODE_CHANGED)) {
                    schedulePrefetch()
                }
                if (events.contains(Player.EVENT_PLAYBACK_STATE_CHANGED) && player.playbackState == Player.STATE_READY) lastError = null
                changed()
            }

            override fun onPlayerError(error: PlaybackException) {
                Log.w(TAG, "playback error", error)
                lastError = error.errorCodeName
                // try again from where it was (the server back, a file replaced meanwhile)
                main.postDelayed({ exo?.let { if (it.mediaItemCount > 0) { it.prepare(); it.play() } } }, 5000)
                changed()
            }
        })
        exo = p
        tick()
        return p
    }

    private fun item(t: PhoneTrack): MediaItem? {
        val local = OfflineStore.file(app, t)
        val uri = local?.let { Uri.fromFile(it).toString() } ?: PhoneCache.url(app, t) ?: return null
        val meta = MediaMetadata.Builder()
            .setTitle(t.title).setArtist(t.artist).setAlbumTitle(t.album)
            .setArtworkUri(PhoneCache.artUrl(app, t)?.let(Uri::parse))
            .setTrackNumber(t.trackNo.takeIf { it > 0 })
            .setIsPlayable(true).setIsBrowsable(false)
            .build()
        return MediaItem.Builder().setUri(uri).setMediaId("${t.id}").setCustomCacheKey(t.cacheKey).setTag(t).setMediaMetadata(meta).build()
    }

    private fun trackAt(p: Player, i: Int): PhoneTrack? = p.getMediaItemAt(i).localConfiguration?.tag as? PhoneTrack

    fun tracks(): List<PhoneTrack> {
        val p = exo ?: return emptyList()
        return (0 until p.mediaItemCount).mapNotNull { trackAt(p, it) }
    }

    /** Replace the queue and play from [start]. */
    fun play(ctx: Context, list: List<PhoneTrack>, start: Int, positionMs: Long = 0) {
        // as a speaker zone the phone doesn't play on its own (one or the other)
        if (Prefs.playbackMode(ctx) != Prefs.MODE_PHONE) return
        val p = player(ctx)
        val items = list.mapNotNull(::item)
        if (items.isEmpty()) return
        val wasActive = active
        p.setMediaItems(items, start.coerceIn(0, items.size - 1), positionMs)
        p.prepare()
        p.play()
        if (!wasActive) onActive?.invoke(true)
    }

    /** After the playing track ([next]) or at the end. */
    fun add(ctx: Context, list: List<PhoneTrack>, next: Boolean) {
        if (Prefs.playbackMode(ctx) != Prefs.MODE_PHONE) return
        if (!active) return play(ctx, list, 0)
        val p = player(ctx)
        val items = list.mapNotNull(::item)
        if (next) p.addMediaItems(p.currentMediaItemIndex + 1, items) else p.addMediaItems(items)
    }

    /** play, pause, toggle, next, previous, seek (ms), jump (index), shuffle (0/1), repeat (off/all/one), remove (index), stop. */
    fun control(action: String, value: Long = 0, text: String = "") {
        val p = exo ?: return
        when (action) {
            "play" -> { if (p.playbackState == Player.STATE_IDLE) p.prepare(); p.play() }
            "pause" -> p.pause()
            "toggle" -> if (p.isPlaying || p.playWhenReady) p.pause() else { if (p.playbackState == Player.STATE_IDLE) p.prepare(); p.play() }
            "next" -> p.seekToNextMediaItem()
            "previous" -> p.seekToPrevious()
            "seek" -> p.seekTo(value.coerceAtLeast(0))
            "jump" -> if (value in 0 until p.mediaItemCount) { p.seekTo(value.toInt(), 0); p.play() }
            "shuffle" -> p.shuffleModeEnabled = value != 0L
            "repeat" -> p.repeatMode = when (text) { "all" -> Player.REPEAT_MODE_ALL; "one" -> Player.REPEAT_MODE_ONE; else -> Player.REPEAT_MODE_OFF }
            "remove" -> if (value in 0 until p.mediaItemCount) p.removeMediaItem(value.toInt())
            "stop" -> stop()
        }
    }

    /**
     * The server can be reached again, or on another path (access from away: direct ↔ through
     * WireGuard): a player stopped by an error tries again now, at its position, instead of at
     * its next retry; a waiting read-ahead starts over.
     */
    fun retryNow() {
        val p = exo ?: return
        if (p.mediaItemCount == 0) return
        // play or pause stays as it was
        if (p.playbackState == Player.STATE_IDLE && p.playerError != null) p.prepare()
        schedulePrefetch()
    }

    /** Clear the queue: the media controls follow the zone again. */
    fun stop() {
        val p = exo ?: return
        heard()
        closePlay()
        p.stop()
        p.clearMediaItems()
        prefetchGen.incrementAndGet()
        writer?.cancel()
        onActive?.invoke(false)
        changed()
    }

    /** A download finished: the queue's items for that track switch to the file at the next track. */
    fun refreshSources() {
        val p = exo ?: return
        for (i in 0 until p.mediaItemCount) {
            if (i == p.currentMediaItemIndex) continue
            val t = trackAt(p, i) ?: continue
            if (p.getMediaItemAt(i).localConfiguration?.uri?.scheme == "file" || OfflineStore.file(app, t) == null) continue
            item(t)?.let { p.replaceMediaItem(i, it) }
        }
    }

    // ---------- plays into the history ----------

    private var playing: PhoneTrack? = null
    private var playStarted = 0L
    private var playHeard = 0L
    private var heardAt = 0L

    /** Count the time heard since the last look (only while it really plays). */
    private fun heard() {
        val now = android.os.SystemClock.elapsedRealtime()
        if (exo?.isPlaying == true && playing != null && heardAt > 0) playHeard += now - heardAt
        heardAt = now
    }

    /** The playing item changed: the last one goes into the history, the new one starts. */
    private fun startPlay(transition: Boolean) {
        val p = exo ?: return
        val t = p.currentMediaItem?.localConfiguration?.tag as? PhoneTrack
        // the same item, only the queue around it changed: nothing new (repeat one is a transition)
        if (t == playing && !transition) return
        closePlay()
        playing = t
        playStarted = System.currentTimeMillis()
        playHeard = 0
    }

    private fun closePlay() {
        val t = playing ?: return
        PhonePlays.add(app, t.id, playStarted, playHeard)
        playing = null
        playHeard = 0
    }

    // ---------- read-ahead ----------

    /** The queue in play order from the playing track (shuffle and repeat as set). */
    private fun order(p: Player): List<Int> {
        val tl = p.currentTimeline
        if (tl.isEmpty) return emptyList()
        val out = ArrayList<Int>()
        var i = p.currentMediaItemIndex
        val repeat = if (p.repeatMode == Player.REPEAT_MODE_ONE) Player.REPEAT_MODE_OFF else p.repeatMode
        while (i != C.INDEX_UNSET && i !in out && out.size < 50) {
            out.add(i)
            i = tl.getNextWindowIndex(i, repeat, p.shuffleModeEnabled)
        }
        return out
    }

    private fun schedulePrefetch() {
        val p = exo ?: return
        val tracks = (0 until p.mediaItemCount).map { trackAt(p, it) }
        val order = order(p)
        val count = Prefs.readAhead(app)
        val budget = PhoneCache.limitBytes(app) * 6 / 10
        val gen = prefetchGen.incrementAndGet()
        writer?.cancel()
        prefetch.execute {
            if (gen != prefetchGen.get()) return@execute
            val pick = Readahead.pick(order, count, { tracks[it]?.size ?: 0 }, { i -> tracks[i]?.let { PhoneCache.isReady(app, it) } ?: true }, budget)
            for (i in pick) {
                val t = tracks[i] ?: continue
                var attempt = 0
                while (gen == prefetchGen.get() && !PhoneCache.isReady(app, t)) {
                    val url = PhoneCache.url(app, t) ?: break
                    try {
                        val w = CacheWriter(PhoneCache.cached(app).createDataSource(), DataSpec.Builder().setUri(url).setKey(t.cacheKey).build(), null, null)
                        writer = w
                        w.cache()
                        main.post { changed() }
                        // done but not whole (the file changed size on the server): not again and again
                        if (!PhoneCache.isReady(app, t) && ++attempt > 2) break
                    } catch (e: Exception) {
                        if (gen != prefetchGen.get()) return@execute
                        if (e is HttpDataSource.InvalidResponseCodeException && e.responseCode in 400..499) break
                        attempt++
                        Thread.sleep((attempt * 2000L).coerceAtMost(30_000L))
                    } finally {
                        writer = null
                    }
                }
            }
        }
    }

    // ---------- state ----------

    private fun tick() {
        main.removeCallbacksAndMessages(TICK)
        heard()
        refreshState()
        main.postAtTime({ tick() }, TICK, android.os.SystemClock.uptimeMillis() + if (exo?.isPlaying == true) 1000 else 3000)
    }

    private val TICK = Any()

    private fun changed() {
        refreshState()
        listeners.forEach { runCatching { it() } }
    }

    private fun refreshState() {
        val p = exo
        if (p == null || p.mediaItemCount == 0) {
            stateJson = JSONObject().put("active", false).toString()
            return
        }
        val q = JSONArray()
        val cur = p.currentMediaItemIndex
        var ahead = 0
        var counting = true
        val ord = order(p)
        for (i in 0 until p.mediaItemCount) {
            val t = trackAt(p, i) ?: continue
            val offline = OfflineStore.file(app, t) != null
            val ready = offline || PhoneCache.isCached(app, t)
            q.put(t.toJson().put("ready", ready).put("offline", offline))
        }
        for (i in ord.drop(1)) {
            val t = trackAt(p, i) ?: break
            if (counting && PhoneCache.isReady(app, t)) ahead++ else counting = false
        }
        val t = trackAt(p, cur)
        stateJson = JSONObject()
            .put("active", true)
            .put("playing", p.playWhenReady)
            .put("buffering", p.playbackState == Player.STATE_BUFFERING)
            .put("index", cur)
            .put("position_ms", p.currentPosition)
            .put("at", System.currentTimeMillis())
            .put("duration_ms", if (p.duration == C.TIME_UNSET) (t?.durationMs ?: 0) else p.duration)
            .put("shuffle", p.shuffleModeEnabled)
            .put("repeat", when (p.repeatMode) { Player.REPEAT_MODE_ALL -> "all"; Player.REPEAT_MODE_ONE -> "one"; else -> "off" })
            .put("ahead", ahead)
            .put("error", lastError ?: JSONObject.NULL)
            .put("queue", q)
            .toString()
    }
}
