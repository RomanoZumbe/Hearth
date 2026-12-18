package local.hearth.android

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews
import kotlin.concurrent.thread

/**
 * Home-screen widget for the selected zone: track, zone and play/pause/next/previous. The media
 * service pushes state updates ([update]); the buttons send commands to the server directly.
 */
class HearthWidget : AppWidgetProvider() {
    override fun onUpdate(ctx: Context, mgr: AppWidgetManager, ids: IntArray) {
        val s = last ?: State("Hearth", if (Prefs.server(ctx) == null) "Open the app to set up" else "Nothing playing", "", false)
        render(ctx, mgr, ids, s)
    }

    override fun onReceive(ctx: Context, intent: Intent) {
        val action = intent.getStringExtra(EXTRA_ACTION)
        if (intent.action == ACTION && action != null) {
            val pending = goAsync()
            thread(name = "widget") {
                try {
                    val server = Prefs.server(ctx)
                    val zone = Prefs.zone(ctx)
                    if (server != null && zone != null) HearthClient(server, Prefs.accessKey(ctx), AwayNet.get(ctx)::install).controlBlocking(zone, action)
                } finally {
                    pending.finish()
                }
            }
            return
        }
        super.onReceive(ctx, intent)
    }

    data class State(val title: String, val subtitle: String, val zone: String, val playing: Boolean)

    companion object {
        private const val ACTION = "local.hearth.android.WIDGET"
        private const val EXTRA_ACTION = "action"
        @Volatile private var last: State? = null

        /** Called by the media service when the selected zone changes. */
        fun update(ctx: Context, s: State) {
            if (s == last) return
            last = s
            val mgr = AppWidgetManager.getInstance(ctx)
            val ids = mgr.getAppWidgetIds(ComponentName(ctx, HearthWidget::class.java))
            if (ids.isNotEmpty()) render(ctx, mgr, ids, s)
        }

        private fun button(ctx: Context, action: String, code: Int): PendingIntent =
            PendingIntent.getBroadcast(
                ctx, code, Intent(ctx, HearthWidget::class.java).setAction(ACTION).putExtra(EXTRA_ACTION, action),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )

        private fun render(ctx: Context, mgr: AppWidgetManager, ids: IntArray, s: State) {
            val v = RemoteViews(ctx.packageName, R.layout.widget)
            v.setTextViewText(R.id.widget_title, s.title)
            v.setTextViewText(R.id.widget_subtitle, listOf(s.subtitle, s.zone).filter { it.isNotEmpty() }.joinToString(" · "))
            v.setImageViewResource(R.id.widget_play, if (s.playing) R.drawable.ic_w_pause else R.drawable.ic_w_play)
            v.setOnClickPendingIntent(R.id.widget_play, button(ctx, "play_pause", 1))
            v.setOnClickPendingIntent(R.id.widget_next, button(ctx, "next", 2))
            v.setOnClickPendingIntent(R.id.widget_prev, button(ctx, "previous", 3))
            v.setOnClickPendingIntent(
                R.id.widget_root,
                PendingIntent.getActivity(ctx, 4, Intent(ctx, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE),
            )
            mgr.updateAppWidget(ids, v)
        }
    }
}
