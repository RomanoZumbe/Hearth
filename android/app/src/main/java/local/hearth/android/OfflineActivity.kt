package local.hearth.android

import android.app.Activity
import android.content.ComponentName
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import org.json.JSONObject

/**
 * The offline music (offline plan, phase 5): a plain list of the albums and playlists kept on
 * the phone, without the server. A tap opens one, a track plays it from there on the phone's
 * own player; a small player at the bottom. Opens by itself when the server can't be reached.
 */
@UnstableApi
class OfflineActivity : Activity() {
    private lateinit var list: LinearLayout
    private lateinit var mini: LinearLayout
    private lateinit var miniTitle: TextView
    private lateinit var miniPlay: Button
    private var open: OfflineItem? = null
    private var controller: ListenableFuture<MediaController>? = null
    private val listener = { paintMini() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val root = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setBackgroundColor(BG) }
        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            WindowInsetsCompat.CONSUMED
        }
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(16), dp(16), dp(16), dp(16)) }
        root.addView(ScrollView(this).apply { addView(list) }, LinearLayout.LayoutParams(-1, 0, 1f))
        miniTitle = text("", 15f).apply { maxLines = 1; ellipsize = TextUtils.TruncateAt.END }
        miniPlay = button("Pause") { PhonePlayback.control("toggle") }
        mini = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(8), dp(8), dp(8))
            setBackgroundColor(Color.parseColor("#221E19"))
            addView(miniTitle, LinearLayout.LayoutParams(0, -2, 1f))
            addView(miniPlay)
            addView(button("Next") { PhonePlayback.control("next") })
        }
        root.addView(mini)
        setContentView(root)
        // binding the media service keeps the notification and lock-screen controls
        controller = MediaController.Builder(this, SessionToken(this, ComponentName(this, HearthMediaService::class.java))).buildAsync()
        PhonePlayback.listeners.add(listener)
        DownloadService.listeners.add(listener)
        showItems()
        paintMini()
    }

    override fun onDestroy() {
        PhonePlayback.listeners.remove(listener)
        DownloadService.listeners.remove(listener)
        controller?.let { MediaController.releaseFuture(it) }
        super.onDestroy()
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        if (open != null) showItems() else @Suppress("DEPRECATION") super.onBackPressed()
    }

    private fun showItems() {
        open = null
        list.removeAllViews()
        list.addView(text("Offline music", 24f, bold = true))
        val items = OfflineStore.items(this).sortedBy { it.title.lowercase() }
        if (items.isEmpty()) {
            list.addView(text("Nothing is kept on this phone yet. In Hearth, open an album or playlist and choose “Make available offline”.", color = MUTED))
        }
        for (i in items) {
            val (have, all) = OfflineStore.progress(this, i)
            val sub = if (have < all) "${i.subtitle} · $have of $all downloaded" else i.subtitle
            list.addView(row(i.coverAlbum, i.title, sub) { showItem(i) })
        }
        list.addView(button("Back to Hearth") { finish() }.apply { (layoutParams as? LinearLayout.LayoutParams)?.topMargin = dp(16) })
    }

    private fun showItem(i: OfflineItem) {
        open = i
        list.removeAllViews()
        list.addView(button("‹ Offline music") { showItems() })
        list.addView(text(i.title, 22f, bold = true))
        list.addView(text(i.subtitle, color = MUTED))
        val playable = i.tracks.filter { OfflineStore.file(this, it) != null }
        list.addView(LinearLayout(this).apply {
            addView(button("Play") { play(playable, 0, false) })
            addView(button("Shuffle") { play(playable, 0, true) })
        })
        for ((n, t) in i.tracks.withIndex()) {
            val here = OfflineStore.file(this, t) != null
            val label = if (i.kind == "album" && t.trackNo > 0) "${t.trackNo}. ${t.title}" else t.title
            val sub = listOf(t.artist, mmss(t.durationMs), if (here) "" else "not downloaded yet").filter { it.isNotEmpty() }.joinToString(" · ")
            list.addView(row(if (i.kind == "playlist") t.albumId else 0, label, sub, dim = !here) {
                if (here) play(playable, playable.indexOf(t).coerceAtLeast(0), false)
            })
            if (n > 500) break
        }
    }

    private fun play(tracks: List<PhoneTrack>, start: Int, shuffle: Boolean) {
        if (tracks.isEmpty()) return
        PhonePlayback.play(this, tracks, start)
        PhonePlayback.control("shuffle", if (shuffle) 1 else 0)
        if (shuffle) PhonePlayback.control("jump", (tracks.indices).random().toLong())
    }

    private fun paintMini() {
        val s = runCatching { JSONObject(PhonePlayback.stateJson) }.getOrNull()
        if (s == null || !s.optBoolean("active")) { mini.visibility = View.GONE; return }
        mini.visibility = View.VISIBLE
        val q = s.optJSONArray("queue")
        val cur = q?.optJSONObject(s.optInt("index"))
        miniTitle.text = cur?.let { "${it.optString("title")} · ${it.optString("artist")}" } ?: ""
        miniPlay.text = if (s.optBoolean("playing")) "Pause" else "Play"
    }

    private fun row(albumId: Long, title: String, sub: String, dim: Boolean = false, onClick: () -> Unit): View {
        val r = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, dp(6), 0, dp(6))
            setOnClickListener { onClick() }
            alpha = if (dim) 0.5f else 1f
        }
        if (albumId > 0) {
            val img = ImageView(this).apply {
                scaleType = ImageView.ScaleType.CENTER_CROP
                background = GradientDrawable().apply { setColor(Color.parseColor("#2A251F")); cornerRadius = dp(4).toFloat() }
                clipToOutline = true
                OfflineStore.cover(this@OfflineActivity, albumId)?.let { f -> runCatching { setImageBitmap(BitmapFactory.decodeFile(f.path, BitmapFactory.Options().apply { inSampleSize = 4 })) } }
            }
            r.addView(img, LinearLayout.LayoutParams(dp(52), dp(52)).apply { rightMargin = dp(12) })
        }
        val col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        col.addView(text(title, 16f).apply { maxLines = 1; ellipsize = TextUtils.TruncateAt.END; setPadding(0, 0, 0, 0) })
        col.addView(text(sub, 13f, color = MUTED).apply { maxLines = 1; ellipsize = TextUtils.TruncateAt.END; setPadding(0, 0, 0, 0) })
        r.addView(col, LinearLayout.LayoutParams(0, -2, 1f))
        return r
    }

    private fun mmss(ms: Long): String = if (ms <= 0) "" else "%d:%02d".format(ms / 60000, ms / 1000 % 60)

    private fun text(s: String, size: Float = 15f, color: Int = FG, bold: Boolean = false) = TextView(this).apply {
        text = s
        textSize = size
        setTextColor(color)
        if (bold) setTypeface(typeface, android.graphics.Typeface.BOLD)
        setPadding(0, dp(6), 0, dp(6))
    }

    private fun button(label: String, onClick: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        setOnClickListener { onClick() }
        layoutParams = LinearLayout.LayoutParams(-2, -2)
    }

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

    companion object {
        private val BG = Color.parseColor("#16130F")
        private val FG = Color.parseColor("#EDE6DC")
        private val MUTED = Color.parseColor("#A89F93")
    }
}
