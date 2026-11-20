package local.hearth.android

import android.app.PendingIntent
import android.content.Intent
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService

/**
 * Media session for the selected Hearth zone. media3 turns it into the media notification,
 * the quick-settings player and lock-screen controls, handles headset buttons, and routes the
 * volume keys to the zone (remote playback).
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
        session = MediaSession.Builder(this, p).setSessionActivity(open).build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Keep the controls while the zone plays; otherwise go away with the app.
        if (player?.playWhenReady != true) stopSelf()
    }

    override fun onDestroy() {
        session?.release()
        player?.release()
        session = null
        player = null
        super.onDestroy()
    }
}
