package local.hearth.android

import android.os.Handler
import android.os.Looper
import android.util.Log
import okhttp3.Call
import okhttp3.Callback
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.TimeUnit

/** What the media controls need to know about a zone (from the server's zone snapshot). */
data class ZoneState(
    val id: String,
    val name: String,
    val state: String,
    val index: Int,
    val positionMs: Long,
    val positionAt: Long,
    val queue: List<QueueEntry>,
    val volume: Int,
    val muted: Boolean,
    val outputIds: List<String>,
    val external: String?,
    val liveTitle: String?,
    /** Party mode is on in this zone. */
    val party: Boolean = false,
    /** Who is listening here (shared listening): user ids. */
    val listeners: List<Long> = emptyList(),
) {
    val playing get() = state == "playing"
    val current get() = queue.getOrNull(index)
}

data class QueueEntry(
    val trackId: Long,
    val title: String,
    val artist: String,
    val album: String,
    val albumId: Long,
    val durationMs: Long,
    val artUrl: String?,
    val source: String?,
    /** The item's id in its queue, and who queued it (a user id; 0: nobody known). */
    val uid: Long = 0,
    val addedBy: Long = 0,
) {
    val live get() = source == "radio" || source == "capture" || durationMs <= 0
}

/**
 * Connection to a Hearth server: zone state over the WebSocket event stream, commands over REST.
 * All listener callbacks run on the main thread.
 */
class HearthClient(
    val baseUrl: String,
    private val key: String? = null,
    /** Routing for the connections: through the tunnel when away (AwayNet.install). */
    routing: (OkHttpClient.Builder) -> OkHttpClient.Builder = { it },
) {
    interface Listener {
        fun onZones(zones: Map<String, ZoneState>)
        fun onConnection(connected: Boolean) {}
    }

    private val http = routing(OkHttpClient.Builder())
        .connectTimeout(5, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS) // WebSocket stays open
        .pingInterval(20, TimeUnit.SECONDS)
        .build()
    private val main = Handler(Looper.getMainLooper())
    private val zones = LinkedHashMap<String, ZoneState>()
    private var ws: WebSocket? = null
    private var listener: Listener? = null
    private var closed = false
    private var retryMs = 1000L

    fun start(l: Listener) {
        listener = l
        closed = false
        connect()
    }

    fun stop() {
        closed = true
        ws?.close(1000, null)
        ws = null
        main.removeCallbacksAndMessages(null)
    }

    private fun connect() {
        if (closed) return
        val wsUrl = baseUrl.replaceFirst("http", "ws") + "/api/ws"
        ws = http.newWebSocket(Request.Builder().url(wsUrl).auth().build(), object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                main.post {
                    retryMs = 1000
                    zones.clear()
                    listener?.onConnection(true)
                }
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                val m = runCatching { JSONObject(text) }.getOrNull() ?: return
                main.post { onEvent(m) }
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = reconnect(webSocket)
            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = reconnect(webSocket)
        })
    }

    private fun reconnect(socket: WebSocket) {
        main.post {
            if (ws !== socket) return@post
            ws = null
            listener?.onConnection(false)
            if (!closed) {
                main.postDelayed({ connect() }, retryMs)
                retryMs = (retryMs * 2).coerceAtMost(15_000)
            }
        }
    }

    private fun onEvent(m: JSONObject) {
        when (m.optString("type")) {
            "zone_changed" -> m.optJSONObject("zone")?.let { parseZone(it) }?.let { zones[it.id] = it }
            "zone_removed" -> zones.remove(m.optString("zone_id"))
            "position" -> {
                val id = m.optString("zone_id")
                zones[id]?.let { zones[id] = it.copy(positionMs = m.optLong("position_ms"), positionAt = android.os.SystemClock.elapsedRealtime()) }
            }
            else -> return
        }
        listener?.onZones(zones)
    }

    private fun parseZone(z: JSONObject): ZoneState {
        val outs = z.optJSONArray("outputs")
        var volSum = 0
        var allMuted = true
        val outIds = ArrayList<String>()
        for (i in 0 until (outs?.length() ?: 0)) {
            val o = outs!!.getJSONObject(i)
            volSum += o.optInt("volume")
            allMuted = allMuted && o.optBoolean("muted")
            outIds += o.optString("id")
        }
        val q = z.optJSONArray("queue")
        val queue = (0 until (q?.length() ?: 0)).map { i ->
            val e = q!!.getJSONObject(i)
            QueueEntry(
                trackId = e.optLong("track_id"),
                title = e.optString("title"),
                artist = e.optString("artist"),
                album = e.optString("album"),
                albumId = e.optLong("album_id"),
                durationMs = e.optLong("duration_ms"),
                artUrl = e.optString("art_url").takeIf { it.isNotEmpty() },
                source = e.optString("source").takeIf { it.isNotEmpty() },
                uid = e.optLong("uid"),
                addedBy = if (e.isNull("added_by")) 0 else e.optLong("added_by"),
            )
        }
        return ZoneState(
            id = z.optString("id"),
            name = z.optString("name"),
            state = z.optString("state"),
            index = if (z.isNull("index")) -1 else z.optInt("index", -1),
            positionMs = z.optLong("position_ms"),
            positionAt = android.os.SystemClock.elapsedRealtime(),
            queue = queue,
            volume = if (outIds.isEmpty()) 0 else volSum / outIds.size,
            muted = outIds.isNotEmpty() && allMuted,
            outputIds = outIds,
            external = z.optString("external").takeIf { it.isNotEmpty() && !z.isNull("external") },
            liveTitle = z.optString("live_title").takeIf { it.isNotEmpty() && !z.isNull("live_title") },
            party = z.has("party") && !z.isNull("party"),
            listeners = z.optJSONObject("session")?.optJSONArray("members")?.let { m -> (0 until m.length()).map { m.getJSONObject(it).optLong("id") } } ?: emptyList(),
        )
    }

    /** Artwork URL for a queue entry (local album art or the item's own picture). */
    fun artUrl(e: QueueEntry): String? = e.artUrl ?: if (e.albumId > 0) "$baseUrl/api/albums/${e.albumId}/art" else null

    // ----- commands -----

    fun control(zone: String, action: String, extra: Map<String, Any> = emptyMap()) {
        val body = JSONObject(extra + mapOf("action" to action))
        post("/api/zones/$zone/control", body)
    }

    /** Same as [control], but waits for the answer (for broadcast receivers). */
    fun controlBlocking(zone: String, action: String) {
        val req = Request.Builder()
            .url("$baseUrl/api/zones/$zone/control")
            .auth()
            .post(JSONObject(mapOf("action" to action)).toString().toRequestBody("application/json".toMediaType()))
            .build()
        runCatching { http.newCall(req).execute().close() }.onFailure { Log.w(TAG, "control $action failed: $it") }
    }

    fun setMuted(z: ZoneState, muted: Boolean) {
        for (id in z.outputIds) post("/api/outputs/${java.net.URLEncoder.encode(id, "UTF-8")}/volume", JSONObject(mapOf("muted" to muted)))
    }

    private fun post(path: String, body: JSONObject) {
        val req = Request.Builder()
            .url(baseUrl + path)
            .auth()
            .post(body.toString().toRequestBody("application/json".toMediaType()))
            .build()
        http.newCall(req).enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                Log.w(TAG, "POST $path failed: $e")
            }

            override fun onResponse(call: Call, response: Response) {
                if (!response.isSuccessful) Log.w(TAG, "POST $path: HTTP ${response.code}")
                response.close()
            }
        })
    }

    private fun Request.Builder.auth(): Request.Builder = if (key != null) header("Authorization", "Bearer $key") else this

    companion object {
        private const val TAG = "HearthClient"

        /**
         * Blocking check that a URL is a Hearth server (GET /api/status): null if not, else the
         * server's stable id ("" from a server too old to have one).
         */
        fun probe(url: String, routing: (OkHttpClient.Builder) -> OkHttpClient.Builder = { it }): String? = runCatching {
            val c = routing(OkHttpClient.Builder()).connectTimeout(3, TimeUnit.SECONDS).readTimeout(3, TimeUnit.SECONDS).build()
            c.newCall(Request.Builder().url("$url/api/status").build()).execute().use { r ->
                val body = r.body?.string()
                if (r.isSuccessful && body?.contains("library") == true) runCatching { JSONObject(body).optString("id") }.getOrDefault("") else null
            }
        }.getOrNull()
    }
}
