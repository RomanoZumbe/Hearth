package local.hearth.android

import android.app.PendingIntent
import android.content.Intent
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSourceBitmapLoader
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService

/**
 * Media session for the selected Hearth zone. media3 turns it into the media notification,
 * the quick-settings player and lock-screen controls, handles headset buttons, and routes the
 * volume keys to the zone (remote playback). While the phone plays on its own ([PhonePlayback],
 * offline plan), the session shows that player instead.
 */
@UnstableApi
class HearthMediaService : MediaSessionService() {
    private var session: MediaSession? = null
    private var player: ZonePlayer? = null

    override fun onCreate() {
        super.onCreate()
        val p = ZonePlayer(this)
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        player = p
        val phone = PhonePlayback.player(this)
        val s = MediaSession.Builder(this, if (PhonePlayback.active) phone else p)
            .setSessionActivity(open)
            // covers with the person's token (servers with accounts), downloaded covers from files
            .setBitmapLoader(DataSourceBitmapLoader(DataSourceBitmapLoader.DEFAULT_EXECUTOR_SERVICE.get(), PhoneCache.forImages(this)))
            .build()
        session = s
        PhonePlayback.onActive = { active -> session?.player = if (active) phone else p }
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Keep the controls while the zone or the phone plays; otherwise go away with the app.
        if (session?.player?.playWhenReady != true) stopSelf()
    }

    override fun onDestroy() {
        PhonePlayback.onActive = null
        session?.release()
        player?.release()
        session = null
        player = null
        super.onDestroy()
    }
}
