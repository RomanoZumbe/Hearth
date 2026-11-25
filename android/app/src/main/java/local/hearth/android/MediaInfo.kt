package local.hearth.android

/**
 * What the phone plays, as its active media session says, turned into Hearth's InputMeta
 * message (HEP type 28, JSON). Plain Kotlin, so it is unit-tested on the JVM.
 */
data class MediaInfo(
    val title: String,
    val artist: String = "",
    val album: String = "",
    val durationMs: Long? = null,
    val positionMs: Long? = null,
    val playing: Boolean = false,
    /** The app playing it ("Spotify"). */
    val player: String? = null,
    /** The cover, scaled down, as base64 (JPEG). */
    val artB64: String? = null,
) {
    /** Same track and state (the position doesn't count). */
    fun sameAs(o: MediaInfo?): Boolean =
        o != null && o.title == title && o.artist == artist && o.album == album && o.playing == playing && o.player == player && (o.artB64 != null) == (artB64 != null)

    fun toJson(): String = buildString {
        append("{\"dev\":\"capture\",\"source\":\"android\"")
        append(",\"title\":").append(quote(title))
        append(",\"artist\":").append(quote(artist))
        append(",\"album\":").append(quote(album))
        durationMs?.takeIf { it > 0 }?.let { append(",\"duration_ms\":").append(it) }
        positionMs?.takeIf { it >= 0 }?.let { append(",\"position_ms\":").append(it) }
        append(",\"playing\":").append(playing)
        player?.takeIf { it.isNotBlank() }?.let { append(",\"player\":").append(quote(it)) }
        artB64?.let { append(",\"art\":").append(quote(it)) }
        append('}')
    }

    companion object {
        /** Clears what the server shows for the phone's audio. */
        const val CLEAR = "{\"dev\":\"capture\",\"source\":\"android\",\"title\":\"\"}"

        fun quote(s: String): String = buildString(s.length + 2) {
            append('"')
            for (c in s) when {
                c == '"' -> append("\\\"")
                c == '\\' -> append("\\\\")
                c == '\n' -> append("\\n")
                c == '\r' -> append("\\r")
                c == '\t' -> append("\\t")
                c < ' ' -> append("\\u%04x".format(c.code))
                else -> append(c)
            }
            append('"')
        }
    }
}
