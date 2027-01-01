package local.hearth.android

import android.content.Context
import android.content.SharedPreferences

/** App settings: which Hearth server to use and which zone the media controls follow. */
object Prefs {
    private const val FILE = "hearth"
    const val KEY_SERVER = "server"
    const val KEY_ZONE = "zone"

    fun of(ctx: Context): SharedPreferences = ctx.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    /** Base URL like "http://192.168.1.10:9330", or null before setup. */
    fun server(ctx: Context): String? = of(ctx).getString(KEY_SERVER, null)

    fun setServer(ctx: Context, url: String?) {
        movedFrom = null
        of(ctx).edit().putString(KEY_SERVER, url).apply()
    }

    /** Where the server was before [moveServer] in this run of the app: tracks queued before still name it. */
    @Volatile
    var movedFrom: String? = null
        private set

    /** The same server at another address: what belongs to it (its id, the tokens) stays valid. */
    fun moveServer(ctx: Context, url: String) {
        val p = of(ctx)
        val old = server(ctx)
        movedFrom = old
        val e = p.edit().putString(KEY_SERVER, url)
        for (k in listOf("server_id_server", KEY_DEVICE_SERVER, "user_token_server")) if (old != null && p.getString(k, null) == old) e.putString(k, url)
        e.apply()
    }

    /**
     * The server's stable id (`id` in `/api/status`), for the server the app uses now: access
     * from away checks it, so a different Hearth at the same address isn't taken for ours.
     */
    fun serverId(ctx: Context): String? {
        val p = of(ctx)
        return p.getString("server_id", null)?.takeIf { p.getString("server_id_server", null) == server(ctx) }
    }

    fun setServerId(ctx: Context, id: String?) =
        of(ctx).edit().putString("server_id", id).putString("server_id_server", if (id == null) null else server(ctx)).apply()

    /** The home network's pairing service, as the server last named it (access from away). */
    fun awayService(ctx: Context): String? = of(ctx).getString("away_service", null)
    fun setAwayService(ctx: Context, url: String?) = of(ctx).edit().putString("away_service", url).apply()

    const val KEY_ENDPOINT = "endpoint_enabled"
    const val KEY_ENDPOINT_STATUS = "endpoint_status"

    /** The speaker switch as set (it only counts in speaker mode, see [endpointEnabled]). */
    fun speakerSwitch(ctx: Context) = of(ctx).getBoolean(KEY_ENDPOINT, false)

    /** Phone as a speaker: switched on, and the app is in speaker mode (never with its own player). */
    fun endpointEnabled(ctx: Context) = speakerSwitch(ctx) && playbackMode(ctx) == MODE_SPEAKER

    const val MODE_SPEAKER = "speaker"
    const val MODE_PHONE = "phone"

    /**
     * How the phone plays: as a speaker (a zone of the server, in sync with the rooms) or with its
     * own player (on the go, read-ahead, offline music). One or the other, never both. Before the
     * choice existed: speaker mode where the speaker was switched on, else the own player.
     */
    fun playbackMode(ctx: Context): String =
        of(ctx).getString("playback_mode", null)?.takeIf { it == MODE_SPEAKER || it == MODE_PHONE }
            ?: (if (speakerSwitch(ctx)) MODE_SPEAKER else MODE_PHONE).also { setPlaybackMode(ctx, it) }

    fun setPlaybackMode(ctx: Context, mode: String) = of(ctx).edit().putString("playback_mode", mode).apply()
    fun setEndpointEnabled(ctx: Context, on: Boolean) = of(ctx).edit().putBoolean(KEY_ENDPOINT, on).apply()
    fun endpointStatus(ctx: Context): String = of(ctx).getString(KEY_ENDPOINT_STATUS, "off") ?: "off"
    fun setEndpointStatus(ctx: Context, s: String) = of(ctx).edit().putString(KEY_ENDPOINT_STATUS, s).apply()
    /** TCP port of the server's endpoint protocol (from discovery; 9331 by default). */
    fun endpointPort(ctx: Context) = of(ctx).getInt("endpoint_port", 9331)
    fun setEndpointPort(ctx: Context, port: Int) = of(ctx).edit().putInt("endpoint_port", port).apply()

    /** Offer the phone's audio as a live input in Hearth. */
    fun captureEnabled(ctx: Context) = of(ctx).getBoolean("capture_enabled", false)
    fun setCaptureEnabled(ctx: Context, on: Boolean) = of(ctx).edit().putBoolean("capture_enabled", on).apply()
    /** Tell Hearth what the phone plays while its audio is shared (on by default; needs notification access). */
    fun mediaInfoEnabled(ctx: Context) = of(ctx).getBoolean("media_info", true)
    fun setMediaInfoEnabled(ctx: Context, on: Boolean) = of(ctx).edit().putBoolean("media_info", on).apply()
    /** Test hook (emulator): also capture Hearth's own playback. Never set by the app itself. */
    @Volatile var captureIncludeSelf = false

    const val KEY_ACCESS = "access_key"

    const val KEY_DEVICE = "device_token"
    const val KEY_DEVICE_SERVER = "device_token_server"

    /**
     * What the app's own services (speaker, media controls, tile, widget) log in with: the device
     * token this server gave the app when someone logged in (servers with user accounts), else the
     * server's access key (taken from the web login cookie).
     */
    fun accessKey(ctx: Context): String? = deviceToken(ctx) ?: of(ctx).getString(KEY_ACCESS, null)

    /** The device token, if it belongs to the server the app uses now. */
    fun deviceToken(ctx: Context): String? {
        val p = of(ctx)
        return p.getString(KEY_DEVICE, null)?.takeIf { p.getString(KEY_DEVICE_SERVER, null) == server(ctx) }
    }

    /** Keep a device token for the current server (from the web app, after a login). */
    fun setDeviceToken(ctx: Context, token: String) {
        of(ctx).edit().putString(KEY_DEVICE, token).putString(KEY_DEVICE_SERVER, server(ctx)).apply()
    }

    /** Copy the key from the WebView's login cookie; returns true if it changed. */
    fun refreshAccessKey(ctx: Context): Boolean {
        val server = server(ctx) ?: return false
        val cookies = runCatching { android.webkit.CookieManager.getInstance().getCookie(server) }.getOrNull() ?: ""
        val key = cookies.split(';').map { it.trim() }.firstOrNull { it.startsWith("hearth_key=") }?.removePrefix("hearth_key=")?.takeIf { it.isNotEmpty() }
        // No cookie visible (WebView not started yet, or cookies not loaded): keep what we have.
        if (key == null || key == of(ctx).getString(KEY_ACCESS, null)) return false
        of(ctx).edit().putString(KEY_ACCESS, key).apply()
        return true
    }

    fun zone(ctx: Context): String? = of(ctx).getString(KEY_ZONE, null)

    /** Who is logged in to the web app (a user id; 0: a guest or no accounts), for "up next". */
    fun userId(ctx: Context): Long = of(ctx).getLong("user_id", 0)
    fun setUserId(ctx: Context, id: Long) = of(ctx).edit().putLong("user_id", id).apply()
    /** Tell the person when their song is up next (on by default). */
    fun upNextEnabled(ctx: Context) = of(ctx).getBoolean("up_next", true)
    fun setUpNextEnabled(ctx: Context, on: Boolean) = of(ctx).edit().putBoolean("up_next", on).apply()

    // ---- playing on the phone itself (offline plan)
    const val KEY_USER_TOKEN = "user_token"

    /** The logged-in person's token for the phone's own player and downloads (this server only). */
    fun userToken(ctx: Context): String? {
        val p = of(ctx)
        return p.getString(KEY_USER_TOKEN, null)?.takeIf { p.getString("user_token_server", null) == server(ctx) }
    }
    fun setUserToken(ctx: Context, token: String?) =
        of(ctx).edit().putString(KEY_USER_TOKEN, token).putString("user_token_server", if (token == null) null else server(ctx)).apply()
    /** The read-ahead cache's size (MB; 1 GB by default). */
    fun cacheMb(ctx: Context): Long = of(ctx).getLong("cache_mb", 1024).coerceIn(100, 32_768)
    fun setCacheMb(ctx: Context, mb: Long) = of(ctx).edit().putLong("cache_mb", mb.coerceIn(100, 32_768)).apply()
    /** How many next tracks are loaded ahead (3 by default). */
    fun readAhead(ctx: Context): Int = of(ctx).getInt("read_ahead", 3).coerceIn(0, 20)
    fun setReadAhead(ctx: Context, n: Int) = of(ctx).edit().putInt("read_ahead", n.coerceIn(0, 20)).apply()
    /** Downloads only on Wi-Fi (on by default). */
    fun wifiOnly(ctx: Context): Boolean = of(ctx).getBoolean("wifi_only", true)
    fun setWifiOnly(ctx: Context, on: Boolean) = of(ctx).edit().putBoolean("wifi_only", on).apply()

    fun setZone(ctx: Context, id: String) = of(ctx).edit().putString(KEY_ZONE, id).apply()

    /** "host", "host:port" or a full URL → "http://host:port" (an https address keeps https's own port). */
    fun normalize(input: String): String? {
        var s = input.trim().trimEnd('/')
        if (s.isEmpty()) return null
        if (!s.startsWith("http://") && !s.startsWith("https://")) s = "http://$s"
        val afterScheme = s.substringAfter("://")
        val hostPort = afterScheme.substringBefore('/')
        if (hostPort.isEmpty()) return null
        val hasPort = hostPort.substringAfterLast(']').contains(':')
        return if (hasPort) s.substringBefore("://") + "://" + hostPort else s.substringBefore("://") + "://" + hostPort + if (s.startsWith("https://")) "" else ":9330"
    }
}
