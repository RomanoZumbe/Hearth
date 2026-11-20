package local.hearth.android

import android.content.ComponentName
import android.graphics.drawable.Icon
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.MoreExecutors

/**
 * Quick-settings tile: shows what the selected zone plays and toggles play/pause. It talks to
 * the app's media session, so it controls the same zone as the notification.
 */
@UnstableApi
class HearthTileService : TileService() {
    private var future: ListenableFuture<MediaController>? = null
    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) = refresh(player)
    }

    override fun onStartListening() {
        if (Prefs.server(this) == null) return paint(null)
        val f = MediaController.Builder(this, SessionToken(this, ComponentName(this, HearthMediaService::class.java))).buildAsync()
        future = f
        f.addListener({
            val c = runCatching { f.get() }.getOrNull() ?: return@addListener
            c.addListener(listener)
            refresh(c)
        }, MoreExecutors.directExecutor())
    }

    override fun onStopListening() {
        future?.let { MediaController.releaseFuture(it) }
        future = null
    }

    override fun onClick() {
        val c = future?.takeIf { it.isDone }?.let { runCatching { it.get() }.getOrNull() } ?: return
        if (c.mediaItemCount == 0) return
        if (c.isPlaying) c.pause() else c.play()
    }

    private fun refresh(p: Player) = paint(p)

    private fun paint(p: Player?) {
        val tile = qsTile ?: return
        val meta = p?.mediaMetadata
        tile.icon = Icon.createWithResource(this, R.drawable.ic_flame)
        tile.label = meta?.title?.toString()?.takeIf { it.isNotEmpty() } ?: "Hearth"
        tile.subtitle = when {
            p == null -> "Not set up"
            p.mediaItemCount == 0 -> "Nothing playing"
            else -> meta?.artist?.toString() ?: ""
        }
        tile.state = when {
            p == null || p.mediaItemCount == 0 -> Tile.STATE_UNAVAILABLE
            p.isPlaying -> Tile.STATE_ACTIVE
            else -> Tile.STATE_INACTIVE
        }
        tile.updateTile()
    }
}
