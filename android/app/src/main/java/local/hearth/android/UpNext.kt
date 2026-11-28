package local.hearth.android

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat

/**
 * "Your song is up next" (multi-user plan, phase 8): when the item after the one playing in a
 * zone was queued by the person logged in to the app, a phone notification says so, once per
 * item. Only in a zone that is shared: party mode is on, someone else queued something, or
 * someone else is listening there (in your own zone every next track is yours). The person
 * comes from the web app (`HearthApp.setUser`); guests get none.
 */
object UpNext {
    private const val CHANNEL = "up_next"
    private val told = HashSet<Long>()

    /** Whether a zone's queue is shared with others (the same rule as the web app's). */
    fun shared(z: ZoneState, userId: Long): Boolean =
        z.party || z.queue.any { it.addedBy != 0L && it.addedBy != userId } || z.listeners.any { it != userId }

    /** The zones whose next item is the user's and hasn't been told yet (marks them told). */
    fun due(zones: Collection<ZoneState>, userId: Long, told: MutableSet<Long>): List<Pair<ZoneState, QueueEntry>> {
        if (userId <= 0) return emptyList()
        val out = ArrayList<Pair<ZoneState, QueueEntry>>()
        for (z in zones) {
            if (!z.playing || z.index < 0) continue
            val next = z.queue.getOrNull(z.index + 1) ?: continue
            if (next.addedBy != userId || next.uid == 0L || !shared(z, userId) || !told.add(next.uid)) continue
            out += z to next
        }
        return out
    }

    fun check(ctx: Context, zones: Collection<ZoneState>) {
        if (!Prefs.upNextEnabled(ctx)) return
        val due = synchronized(told) { due(zones, Prefs.userId(ctx), told) }
        if (due.isEmpty()) return
        if (Build.VERSION.SDK_INT >= 33 && ctx.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return
        val nm = ctx.getSystemService(NotificationManager::class.java)
        if (nm.getNotificationChannel(CHANNEL) == null) {
            nm.createNotificationChannel(NotificationChannel(CHANNEL, "Your song is up next", NotificationManager.IMPORTANCE_DEFAULT))
        }
        val open = PendingIntent.getActivity(
            ctx, 0, Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        for ((z, e) in due) {
            val n = NotificationCompat.Builder(ctx, CHANNEL)
                .setSmallIcon(R.drawable.ic_flame)
                .setContentTitle("Your song is up next")
                .setContentText(listOf(e.title, e.artist).filter { it.isNotEmpty() }.joinToString(" · ") + " in " + z.name)
                .setContentIntent(open)
                .setAutoCancel(true)
                .setTimeoutAfter(10 * 60 * 1000L)
                .build()
            nm.notify((e.uid % Int.MAX_VALUE).toInt(), n)
        }
    }
}
