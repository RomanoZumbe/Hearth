package local.hearth.android

import android.content.Context
import android.content.SharedPreferences
import android.net.Uri
import android.os.Looper
import android.os.SystemClock
import androidx.media3.common.C
import androidx.media3.common.DeviceInfo
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture

/**
 * A media3 [Player] that mirrors one Hearth zone. It plays nothing itself: Android's media
 * controls (notification, lock screen, headset buttons, volume keys) read its state and send
 * commands, which go to the server. The zone is the one selected in the web interface.
 */
@UnstableApi
class ZonePlayer(private val ctx: Context) : SimpleBasePlayer(Looper.getMainLooper()), HearthClient.Listener,
    SharedPreferences.OnSharedPreferenceChangeListener {

    private var client: HearthClient? = null
    private var zones: Map<String, ZoneState> = emptyMap()

    init {
        Prefs.of(ctx).registerOnSharedPreferenceChangeListener(this)
        connect()
    }

    private fun connect() {
        client?.stop()
        zones = emptyMap()
        client = Prefs.server(ctx)?.let { HearthClient(it, Prefs.accessKey(ctx), AwayNet.get(ctx)::install).also { c -> c.start(this) } }
        invalidateState()
    }

    override fun onSharedPreferenceChanged(p: SharedPreferences, key: String?) {
        when (key) {
            Prefs.KEY_SERVER, Prefs.KEY_ACCESS -> connect()
            Prefs.KEY_ZONE -> invalidateState()
        }
    }

    override fun onZones(zones: Map<String, ZoneState>) {
        this.zones = HashMap(zones)
        invalidateState()
        UpNext.check(ctx, zones.values)
        val z = zone()
        val cur = z?.current
        HearthWidget.update(ctx, HearthWidget.State(
            title = cur?.title ?: "Nothing playing",
            subtitle = if (cur == null || z == null) "" else if (cur.live) z.liveTitle ?: cur.artist else cur.artist,
            zone = z?.name ?: "",
            playing = z?.playing == true,
        ))
    }

    /** Whether the selected zone is played elsewhere (not by this phone). */
    fun isRemote(): Boolean = zone()?.let { EndpointService.outputId(ctx) !in it.outputIds } ?: false

    /** The zone the controls act on: the one picked in the web UI, else a playing one. */
    private fun zone(): ZoneState? {
        Prefs.zone(ctx)?.let { id -> zones[id]?.let { return it } }
        return zones.values.firstOrNull { it.playing } ?: zones.values.minByOrNull { it.name }
    }

    override fun getState(): State {
        val z = zone()
        val c = client
        // The phone's own zone plays locally: the volume keys then work on the phone's volume.
        val local = z != null && EndpointService.outputId(ctx) in z.outputIds
        val device = if (local) DeviceInfo.UNKNOWN else DeviceInfo.Builder(DeviceInfo.PLAYBACK_TYPE_REMOTE).setMinVolume(0).setMaxVolume(100).build()
        val base = State.Builder().setDeviceInfo(device)
        if (z == null || c == null || z.queue.isEmpty() || z.index !in z.queue.indices) {
            return base
                .setAvailableCommands(Player.Commands.Builder().addAll(*COMMON).build())
                .setPlaybackState(Player.STATE_IDLE)
                .setPlaylist(emptyList())
                .setDeviceVolume(z?.volume ?: 0)
                .setIsDeviceMuted(z?.muted ?: false)
                .build()
        }
        val items = z.queue.mapIndexed { i, e ->
            val meta = MediaMetadata.Builder()
                .setTitle(e.title)
                .setArtist(listOf(if (e.live && i == z.index) z.liveTitle ?: e.artist else e.artist, z.name).filter { it.isNotEmpty() }.joinToString(" · "))
                .setAlbumTitle(e.album)
                .setArtworkUri(c.artUrl(e)?.let(Uri::parse))
                .setIsPlayable(true)
                .setIsBrowsable(false)
                .build()
            MediaItemData.Builder("${z.id}/$i/${e.trackId}/${e.title}")
                .setMediaItem(MediaItem.Builder().setMediaId("${e.trackId}").setMediaMetadata(meta).build())
                .setDurationUs(if (e.live) C.TIME_UNSET else e.durationMs * 1000)
                .setIsSeekable(!e.live)
                .build()
        }
        val cur = z.queue[z.index]
        val commands = Player.Commands.Builder().addAll(*COMMON).addAll(
            Player.COMMAND_PLAY_PAUSE, Player.COMMAND_STOP,
            Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
            Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
            Player.COMMAND_SEEK_TO_MEDIA_ITEM, Player.COMMAND_SEEK_TO_DEFAULT_POSITION,
        )
        if (!cur.live) commands.add(Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM)
        val elapsed = if (z.playing) SystemClock.elapsedRealtime() - z.positionAt else 0
        return base
            .setAvailableCommands(commands.build())
            .setPlaylist(items)
            .setCurrentMediaItemIndex(z.index)
            .setPlaybackState(Player.STATE_READY)
            .setPlayWhenReady(z.playing, Player.PLAY_WHEN_READY_CHANGE_REASON_REMOTE)
            .setContentPositionMs(
                if (z.playing) PositionSupplier.getExtrapolating(z.positionMs + elapsed, 1f)
                else PositionSupplier.getConstant(z.positionMs),
            )
            .setDeviceVolume(z.volume)
            .setIsDeviceMuted(z.muted)
            .build()
    }

    private fun send(action: String, extra: Map<String, Any> = emptyMap()): ListenableFuture<*> {
        val z = zone()
        val c = client
        if (z != null && c != null) c.control(z.id, action, extra)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean) = send(if (playWhenReady) "play" else "pause")

    override fun handleStop() = send("stop")

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        val z = zone() ?: return Futures.immediateVoidFuture()
        return when (seekCommand) {
            Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> send("next")
            Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> send("previous")
            else -> if (mediaItemIndex != z.index) send("jump", mapOf("index" to mediaItemIndex))
            else send("seek", mapOf("position_ms" to positionMs.coerceAtLeast(0)))
        }
    }

    override fun handleSetDeviceVolume(deviceVolume: Int, flags: Int) = send("volume", mapOf("volume" to deviceVolume.coerceIn(0, 100)))

    override fun handleIncreaseDeviceVolume(flags: Int): ListenableFuture<*> =
        handleSetDeviceVolume((zone()?.volume ?: 0) + VOLUME_STEP, flags)

    override fun handleDecreaseDeviceVolume(flags: Int): ListenableFuture<*> =
        handleSetDeviceVolume((zone()?.volume ?: 0) - VOLUME_STEP, flags)

    override fun handleSetDeviceMuted(muted: Boolean, flags: Int): ListenableFuture<*> {
        val z = zone()
        if (z != null) client?.setMuted(z, muted)
        return Futures.immediateVoidFuture()
    }

    override fun handleRelease(): ListenableFuture<*> {
        Prefs.of(ctx).unregisterOnSharedPreferenceChangeListener(this)
        client?.stop()
        client = null
        return Futures.immediateVoidFuture()
    }

    companion object {
        private const val VOLUME_STEP = 4
        private val COMMON = intArrayOf(
            Player.COMMAND_GET_CURRENT_MEDIA_ITEM, Player.COMMAND_GET_TIMELINE, Player.COMMAND_GET_METADATA,
            Player.COMMAND_GET_DEVICE_VOLUME, Player.COMMAND_SET_DEVICE_VOLUME, Player.COMMAND_SET_DEVICE_VOLUME_WITH_FLAGS,
            Player.COMMAND_ADJUST_DEVICE_VOLUME, Player.COMMAND_ADJUST_DEVICE_VOLUME_WITH_FLAGS, Player.COMMAND_RELEASE,
        )
    }
}
