package local.hearth.android

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** An album or playlist kept on the phone (offline plan). */
data class OfflineItem(
    /** "album" or "playlist". */
    val kind: String,
    val id: Long,
    val title: String,
    val subtitle: String,
    /** The album whose cover stands for it. */
    val coverAlbum: Long,
    val tracks: List<PhoneTrack>,
    val added: Long,
    val updated: Long,
) {
    val key: String get() = "$kind:$id"

    fun toJson(): JSONObject = JSONObject()
        .put("kind", kind).put("id", id).put("title", title).put("subtitle", subtitle).put("cover_album", coverAlbum)
        .put("tracks", PhoneTrack.toJson(tracks)).put("added", added).put("updated", updated)

    companion object {
        fun parse(o: JSONObject): OfflineItem? {
            val kind = o.optString("kind")
            if (kind != "album" && kind != "playlist") return null
            return OfflineItem(
                kind, o.optLong("id"), o.optString("title"), o.optString("subtitle"), o.optLong("cover_album"),
                PhoneTrack.parseList(o.optJSONArray("tracks")?.toString() ?: "[]"), o.optLong("added"), o.optLong("updated"),
            )
        }

        /** From `/api/offline/resolve`'s answer: its albums and playlists. */
        fun fromResolve(r: JSONObject, now: Long): List<OfflineItem> {
            val out = ArrayList<OfflineItem>()
            r.optJSONArray("albums")?.let { a ->
                for (i in 0 until a.length()) {
                    val o = a.optJSONObject(i) ?: continue
                    val tracks = PhoneTrack.parseList(o.optJSONArray("tracks")?.toString() ?: "[]")
                    out.add(OfflineItem("album", o.optLong("id"), o.optString("title"), o.optString("artist"), o.optLong("id"), tracks, now, now))
                }
            }
            r.optJSONArray("playlists")?.let { a ->
                for (i in 0 until a.length()) {
                    val o = a.optJSONObject(i) ?: continue
                    val tracks = PhoneTrack.parseList(o.optJSONArray("tracks")?.toString() ?: "[]")
                    out.add(OfflineItem("playlist", o.optLong("id"), o.optString("name"), "${tracks.size} tracks", tracks.firstOrNull()?.albumId ?: 0, tracks, now, now))
                }
            }
            return out
        }
    }
}

/**
 * The downloads (offline plan): the original files in the app's own storage (never evicted,
 * gone with the app), the covers, and an index of the albums and playlists kept. A track that
 * is in two items is stored once.
 */
object OfflineStore {
    private val lock = Any()

    fun dir(ctx: Context): File = File(ctx.getExternalFilesDir(null) ?: ctx.filesDir, "offline").also { it.mkdirs() }
    private fun coverDir(ctx: Context) = File(dir(ctx), "covers").also { it.mkdirs() }
    private fun indexFile(ctx: Context) = File(dir(ctx), "index.json")

    /** The downloaded file of this version of a track, complete. */
    fun file(ctx: Context, t: PhoneTrack): File? = File(dir(ctx), t.fileName).takeIf { it.isFile && (t.size <= 0 || it.length() == t.size) }

    /** Where a track's download goes (and its partial file while it loads). */
    fun target(ctx: Context, t: PhoneTrack): File = File(dir(ctx), t.fileName)

    fun cover(ctx: Context, albumId: Long): File? = File(coverDir(ctx), "$albumId").takeIf { albumId > 0 && it.isFile && it.length() > 0 }
    fun coverTarget(ctx: Context, albumId: Long): File = File(coverDir(ctx), "$albumId")

    fun items(ctx: Context): List<OfflineItem> = synchronized(lock) {
        val f = indexFile(ctx)
        if (!f.isFile) return emptyList()
        runCatching {
            val a = JSONObject(f.readText()).optJSONArray("items") ?: JSONArray()
            (0 until a.length()).mapNotNull { a.optJSONObject(it)?.let(OfflineItem::parse) }
        }.getOrDefault(emptyList())
    }

    private fun write(ctx: Context, items: List<OfflineItem>) {
        val tmp = File(dir(ctx), "index.json.tmp")
        tmp.writeText(JSONObject().put("items", JSONArray().also { a -> items.forEach { a.put(it.toJson()) } }).toString())
        tmp.renameTo(indexFile(ctx))
    }

    fun item(ctx: Context, kind: String, id: Long): OfflineItem? = items(ctx).firstOrNull { it.kind == kind && it.id == id }

    /** Add or update an item (its tracks as the server has them now); files no item needs go. */
    fun put(ctx: Context, item: OfflineItem) = synchronized(lock) {
        val old = items(ctx)
        val prev = old.firstOrNull { it.key == item.key }
        val next = old.filter { it.key != item.key } + item.copy(added = prev?.added ?: item.added)
        write(ctx, next)
        sweep(ctx, next)
    }

    fun remove(ctx: Context, kind: String, id: Long) = synchronized(lock) {
        val next = items(ctx).filter { !(it.kind == kind && it.id == id) }
        write(ctx, next)
        sweep(ctx, next)
    }

    fun removeAll(ctx: Context) = synchronized(lock) {
        write(ctx, emptyList())
        sweep(ctx, emptyList())
    }

    /** Delete the files and covers no item needs any more (old versions, removed items). */
    private fun sweep(ctx: Context, items: List<OfflineItem>) {
        val names = items.flatMap { it.tracks }.map { it.fileName }.toSet()
        dir(ctx).listFiles()?.forEach { f ->
            if (f.isFile && f.name != "index.json" && f.name.removeSuffix(".part") !in names) f.delete()
        }
        val albums = items.flatMap { i -> i.tracks.map { it.albumId } + i.coverAlbum }.map { it.toString() }.toSet()
        coverDir(ctx).listFiles()?.forEach { if (it.name !in albums) it.delete() }
    }

    /** Every track an item keeps, once. */
    fun tracks(ctx: Context): List<PhoneTrack> = items(ctx).flatMap { it.tracks }.distinctBy { it.fileName }

    /** How far an item is: tracks on the phone, of all. */
    fun progress(ctx: Context, item: OfflineItem): Pair<Int, Int> = Pair(item.tracks.count { file(ctx, it) != null }, item.tracks.size)

    fun usedBytes(ctx: Context): Long = dir(ctx).walkTopDown().filter { it.isFile }.sumOf { it.length() }
}
