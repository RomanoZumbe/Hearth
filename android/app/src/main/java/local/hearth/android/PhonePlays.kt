package local.hearth.android

import android.content.Context
import android.util.Log
import androidx.media3.common.util.UnstableApi
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

/**
 * What the phone's own player played goes into the person's history (offline plan, phase 6):
 * kept in a file until the server takes it (`POST /api/me/plays`), so plays without the server
 * arrive later with their own time.
 */
@UnstableApi
object PhonePlays {
    private const val MAX = 5000
    private val lock = Any()
    @Volatile private var sending = false

    private fun file(ctx: Context) = File(ctx.applicationContext.filesDir, "phone-plays.json")

    fun pending(ctx: Context): JSONArray = synchronized(lock) {
        runCatching { JSONArray(file(ctx).readText()) }.getOrDefault(JSONArray())
    }

    /** One play: heard for `playedMs` from `started` (ms since 1970). Too short ones (under 1 s) aren't kept. */
    fun add(ctx: Context, trackId: Long, started: Long, playedMs: Long) {
        if (playedMs < 1000) return
        synchronized(lock) {
            val a = pending(ctx)
            a.put(JSONObject().put("track_id", trackId).put("started", started).put("played_ms", playedMs))
            // a phone that never reaches the server again keeps the newest
            val keep = if (a.length() > MAX) JSONArray((a.length() - MAX until a.length()).map { a.get(it) }) else a
            file(ctx).writeText(keep.toString())
        }
        send(ctx)
    }

    /** Hand the kept plays to the server (in the background; they stay when it can't be reached). */
    fun send(ctx: Context) {
        val server = Prefs.server(ctx) ?: return
        if (sending) return
        sending = true
        thread(name = "hearth-plays") {
            try {
                val batch = pending(ctx)
                if (batch.length() == 0) return@thread
                val body = JSONObject().put("device", EndpointService.deviceName(ctx)).put("plays", batch).toString()
                val req = Request.Builder().url("$server/api/me/plays").post(body.toRequestBody("application/json".toMediaType())).build()
                val ok = runCatching { PhoneCache.http(ctx).newCall(req).execute().use { it.isSuccessful } }.getOrDefault(false)
                if (ok) synchronized(lock) {
                    // plays added while sending stay for the next time
                    val now = pending(ctx)
                    file(ctx).writeText(JSONArray((batch.length() until now.length()).map { now.get(it) }).toString())
                }
            } catch (e: Exception) {
                Log.w("HearthPlays", "sending plays", e)
            } finally {
                sending = false
            }
        }
    }
}
