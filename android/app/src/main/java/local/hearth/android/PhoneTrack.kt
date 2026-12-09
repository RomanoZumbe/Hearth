package local.hearth.android

import org.json.JSONArray
import org.json.JSONObject

/**
 * A library track as the phone's own player keeps it (offline plan): what the server's
 * `/api/offline/resolve` says about it. [version] changes when the file on the server changes,
 * so a cached or downloaded copy of an older version isn't played.
 */
data class PhoneTrack(
    val id: Long,
    val title: String,
    val artist: String,
    val album: String,
    val albumId: Long,
    val trackNo: Int,
    val discNo: Int,
    val durationMs: Long,
    val size: Long,
    val version: String,
    val mime: String,
) {
    /** The key of its bytes in the read-ahead cache. */
    val cacheKey: String get() = "t$id-$version"

    /** The file's name in the offline folder. */
    val fileName: String get() = "$id-${version.replace(Regex("[^A-Za-z0-9-]"), "")}.${ext()}"

    private fun ext(): String = when (mime) {
        "audio/flac" -> "flac"
        "audio/mpeg" -> "mp3"
        "audio/mp4" -> "m4a"
        "audio/ogg" -> "ogg"
        "audio/wav" -> "wav"
        "audio/aiff" -> "aiff"
        else -> "bin"
    }

    fun toJson(): JSONObject = JSONObject()
        .put("id", id).put("title", title).put("artist", artist).put("album", album).put("album_id", albumId)
        .put("track_no", trackNo).put("disc_no", discNo).put("duration_ms", durationMs).put("size", size)
        .put("version", version).put("mime", mime)

    companion object {
        fun parse(o: JSONObject): PhoneTrack? {
            val id = o.optLong("id", 0)
            if (id <= 0) return null
            return PhoneTrack(
                id = id,
                title = o.optString("title", ""),
                artist = o.optString("artist", ""),
                album = o.optString("album", ""),
                albumId = o.optLong("album_id", 0),
                trackNo = o.optInt("track_no", 0),
                discNo = o.optInt("disc_no", 0),
                durationMs = o.optLong("duration_ms", 0),
                size = o.optLong("size", 0),
                version = o.optString("version", "").takeIf { it != "null" } ?: "",
                mime = o.optString("mime", "application/octet-stream"),
            )
        }

        fun parseList(json: String): List<PhoneTrack> = runCatching {
            val a = JSONArray(json)
            (0 until a.length()).mapNotNull { a.optJSONObject(it)?.let(::parse) }
        }.getOrDefault(emptyList())

        fun toJson(list: List<PhoneTrack>): JSONArray = JSONArray().also { a -> list.forEach { a.put(it.toJson()) } }
    }
}

/**
 * Which of the coming tracks to load ahead now (offline plan): in play order, the one playing
 * first (a dead spot can come in the middle of it), then up to [count] next ones. Tracks already
 * on the phone (downloaded or fully cached) count as loaded. It stops before the bytes still to
 * fetch would pass [budget] (part of the cache, so read-ahead doesn't push out itself); the
 * playing track is always taken.
 */
object Readahead {
    fun pick(order: List<Int>, count: Int, size: (Int) -> Long, ready: (Int) -> Boolean, budget: Long): List<Int> {
        val out = ArrayList<Int>()
        var bytes = 0L
        for ((n, i) in order.withIndex()) {
            if (n > count) break
            if (ready(i)) continue
            val s = size(i).coerceAtLeast(0)
            if (n > 0 && bytes + s > budget) break
            bytes += s
            out.add(i)
        }
        return out
    }
}
