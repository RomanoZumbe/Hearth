package local.hearth.android

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.media3.common.util.UnstableApi
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature
import de.romanozumbe.homenet.GoTunnelEngine
import de.romanozumbe.homenet.HomeNet
import de.romanozumbe.homenet.HomeNetDns
import de.romanozumbe.homenet.HomeNetLanguage
import de.romanozumbe.homenet.HomeNetSocketFactory
import de.romanozumbe.homenet.HomeNetStatus
import de.romanozumbe.homenet.HomeNetStore
import de.romanozumbe.homenet.NetworkKind
import de.romanozumbe.homenet.NetworkMonitor
import de.romanozumbe.homenet.Pairing
import de.romanozumbe.homenet.PairingException
import de.romanozumbe.homenet.PendingAccess
import de.romanozumbe.homenet.Probe
import de.romanozumbe.homenet.ProbeResult
import de.romanozumbe.homenet.Route
import de.romanozumbe.homenet.TunnelEngine
import de.romanozumbe.homenet.TunnelMode
import de.romanozumbe.homenet.Access
import de.romanozumbe.homenet.WgConfig
import de.romanozumbe.homenet.WgConfigException
import de.romanozumbe.homenet.parseIp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.TimeUnit

/**
 * Access from away: this phone's own WireGuard connection, either from the pairing service of the
 * home network ([pair], when the server names one) or imported once (QR code, .conf file or
 * pasted text), kept sealed with an Android Keystore key. One per process: every connection the app makes to its
 * Hearth server (the WebView, the zone event stream, the phone's player with its read-ahead
 * cache, downloads, plays, the speaker connection, calibration, update check) goes through
 * [HomeNet]'s routing: directly at home, through the tunnel when away. Without a configuration
 * nothing changes (no checks, no proxy, direct as before).
 *
 * The configuration never leaves the phone and is never logged.
 */
class AwayNet private constructor(ctx: Context) {
    private val app = ctx.applicationContext
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val main = Handler(Looper.getMainLooper())
    val store: HomeNetStore = HomeNetStore.forApp(app, "hearth")
    private val monitor = NetworkMonitor(app)

    /** The server the app uses (null before setup). */
    @Volatile
    private var server: Uri? = null

    private val probeBase = OkHttpClient.Builder().retryOnConnectionFailure(false).build()

    /** Is it our Hearth? GET /api/status (open without a login) and its stable `id`. */
    private val probe = Probe { router, timeoutMs ->
        val s = server ?: return@Probe ProbeResult.UNREACHABLE
        val client = net.client(probeBase, router).newBuilder()
            .connectTimeout(timeoutMs, TimeUnit.MILLISECONDS)
            .readTimeout(timeoutMs, TimeUnit.MILLISECONDS)
            .callTimeout(timeoutMs + 500, TimeUnit.MILLISECONDS)
            .build()
        val (result, id) = withContext(Dispatchers.IO) { ServerIdentity.probe(client, s.toString(), Prefs.serverId(app)) }
        // the first answer from a Hearth teaches the app its id (installs from before this check)
        if (result == ProbeResult.OK && id != null && Prefs.serverId(app) == null) Prefs.setServerId(app, id)
        result
    }

    /** The native library loads with the first tunnel only (not at app start). */
    private val engine = TunnelEngine { c, e, d -> GoTunnelEngine.start(c, e, d) }

    // the first https connection after a start takes its time on an older phone; too short would mean WireGuard at home
    val net: HomeNet = HomeNet(scope, engine, probe, monitor.state, directTimeoutMs = 2_500, log = { Log.i(TAG, it) })
    val status: StateFlow<HomeNetStatus> get() = net.status

    /** Sockets and names for connections that aren't OkHttp (the speaker connection). */
    val socketFactory = HomeNetSocketFactory(net.router)
    val dns = HomeNetDns(net.router)

    private val _summary = MutableStateFlow<String?>(null)

    /** Secret-free description of the imported connection (endpoint and address), null = none. */
    val summary: StateFlow<String?> = _summary

    /** Told on the main thread when the route or the settings change. */
    val listeners = CopyOnWriteArraySet<() -> Unit>()

    private var started = false

    // the WebView's proxy (main thread), see applyWebProxy
    private var socks: LocalSocks? = null
    private var proxyOn: String? = null
    private var proxyApplying = false
    private val webWaiting = ArrayList<() -> Unit>()

    /** Getting an access from the pairing service: what the screen shows. */
    sealed interface PairState {
        data object Idle : PairState
        data object Asking : PairState

        /** Waits for the approval at [url] in the browser, which shows the same [code]. */
        data class Waiting(val code: String, val url: String) : PairState
        data class Failed(val message: String) : PairState
    }

    private val _pairing = MutableStateFlow<PairState>(PairState.Idle)
    val pairing: StateFlow<PairState> = _pairing
    private var pairJob: Job? = null

    init {
        HomeNetLanguage.english = true
        net.idleMinutes = store.idleMinutes
        net.dnsOverride = runCatching { HomeNetStore.parseDns(store.dnsOverride) }.getOrDefault(emptyList())
        net.setMode(store.mode)
        val cfg = store.load()
        _summary.value = cfg?.summary
        if (cfg != null) net.setConfig(cfg)
        scope.launch {
            var last: Route? = null
            net.status.collect { st ->
                main.post { listeners.forEach { runCatching { it() } } }
                if (st.route == Route.CHECKING) return@collect
                val was = last
                last = st.route
                if (ServerIdentity.carryOn(was, st.route)) main.post { reachableAgain() }
            }
        }
        sync()
        resumePairing()
    }

    /**
     * The server can be reached again (directly or through the tunnel): what waited for it
     * carries on now instead of at its next retry.
     */
    @androidx.annotation.OptIn(UnstableApi::class)
    private fun reachableAgain() {
        PhonePlays.send(app)
        PhonePlayback.retryNow()
        val dl = DownloadService.status.optString("state")
        if (dl == "offline" || dl == "error") DownloadService.start(app)
    }

    val configured: Boolean get() = net.configured

    /**
     * Blocking: is there a Hearth at [url] through the tunnel? For setting up a server while
     * away (the route checks only know the server the app already uses). Its id or null.
     */
    fun probeThroughTunnel(url: String): String? {
        val host = Uri.parse(url).host ?: return null
        if (!net.configured || net.status.value.mode == TunnelMode.OFF) return null
        try {
            net.ensureTunnel()
        } catch (e: java.io.IOException) {
            return null
        }
        val known = listOfNotNull(server?.host)
        net.setServerHosts(known + host)
        try {
            val c = net.client(probeBase, net.tunnelRouter).newBuilder().callTimeout(8, TimeUnit.SECONDS).build()
            return runCatching {
                c.newCall(Request.Builder().url("$url/api/status").build()).execute().use { r ->
                    val body = r.body?.string()
                    if (r.isSuccessful && body?.contains("library") == true) runCatching { JSONObject(body).optString("id") }.getOrDefault("") else null
                }
            }.getOrNull()
        } finally {
            net.setServerHosts(known)
            if (!started) net.closeTunnel()
        }
    }

    /** Routes [builder]'s connections to the server through the tunnel when away. */
    fun install(builder: OkHttpClient.Builder): OkHttpClient.Builder = net.install(builder)

    /** A plain client routed like the app's others. */
    fun client(): OkHttpClient = install(OkHttpClient.Builder()).build()

    /** Follow the app's server and configuration: checks run only with a configuration. */
    @Synchronized
    fun sync() {
        val s = Prefs.server(app)?.let(Uri::parse)
        val changed = s != server
        server = s
        s?.host?.let { net.setServerHosts(listOf(it)) }
        val want = s != null && net.configured
        when {
            want && !started -> {
                started = true
                monitor.start()
                net.start()
            }
            want && changed -> net.recheck("server changed")
            !want && started -> {
                started = false
                net.stop()
                monitor.stop()
            }
        }
        main.post { applyWebProxy() }
    }

    private fun use(cfg: WgConfig) {
        _summary.value = cfg.summary
        net.setConfig(cfg)
        Log.i(TAG, "WireGuard configuration set (${cfg.endpointHost})")
        sync()
    }

    /** Imports a wg-quick configuration (QR content, file or pasted text). Returns an error or null. */
    fun import(text: String): String? = try {
        val old = store.access
        use(store.save(text))
        giveBack(old)
        null
    } catch (e: WgConfigException) {
        e.message ?: "Not a WireGuard configuration"
    } catch (e: java.io.IOException) {
        e.message ?: "Could not save the configuration"
    }

    /** The pairing service the server names, kept for later (blocking; null: none or no answer). */
    fun findService(): String? {
        val s = server ?: return null
        val answer = runCatching {
            client().newBuilder().callTimeout(6, TimeUnit.SECONDS).build()
                .newCall(Request.Builder().url("$s/api/status").build()).execute().use { r -> if (r.isSuccessful) r.body?.string() else null }
        }.getOrNull() ?: return Prefs.awayService(app)
        return serviceIn(answer).also { Prefs.setAwayService(app, it) }
    }

    /** Asks the service at [url] for an access; [pairing] tells how it goes. Only works at home. */
    fun pair(url: String) = follow(url) {
        _pairing.value = PairState.Asking
        it.begin(ZONE, android.os.Build.MODEL).also { p -> store.pending = p }
    }

    /** Goes on waiting for a request from before Android ended the app. */
    private fun resumePairing() {
        val url = Prefs.awayService(app) ?: return
        val p = store.pending ?: return
        follow(url) { p }
    }

    fun cancelPairing() {
        pairJob?.cancel()
        store.pending = null
        _pairing.value = PairState.Idle
    }

    private fun follow(url: String, start: suspend (Pairing) -> PendingAccess) {
        pairJob?.cancel()
        pairJob = scope.launch {
            try {
                val service = Pairing(pairBase, url)
                val p = start(service)
                _pairing.value = PairState.Waiting(p.code, p.url)
                val paired = service.await(p)
                val old = store.access
                val cfg = store.save(paired)
                use(cfg)
                fitAddress(cfg)
                _pairing.value = PairState.Idle
                giveBack(old)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.w(TAG, "pairing: ${e.javaClass.simpleName}")
                store.pending = null
                _pairing.value = PairState.Failed(e.message ?: "Setting up didn't work")
            }
        }
    }

    /**
     * The new access may not reach the address the app uses. The same Hearth then answers at
     * `https://` the name that came with the access, or without a name (it can't be looked up
     * then) at the plain address the access is for: use that one from now on, and stay logged in.
     */
    private suspend fun fitAddress(cfg: WgConfig) = withContext(Dispatchers.IO) {
        val old = server?.toString() ?: return@withContext
        val direct = net.client(probeBase, net.directRouter).newBuilder().callTimeout(5, TimeUnit.SECONDS)
            // the access's own answer for its name, also where this network's DNS does not know it
            .dns(object : okhttp3.Dns {
                override fun lookup(hostname: String) = cfg.hosts[hostname.lowercase()] ?: okhttp3.Dns.SYSTEM.lookup(hostname)
            })
            .build()
        val status = runCatching {
            direct.newCall(Request.Builder().url("$old/api/status").build()).execute().use { r -> JSONObject(r.body?.string().orEmpty()) }
        }.getOrNull()
        val url = AwayAddress.better(old, cfg, status?.optInt("http_port") ?: 0) ?: return@withContext
        val id = Prefs.serverId(app) ?: status?.optString("id")?.takeIf { it.isNotEmpty() } ?: return@withContext
        // a single lost answer must not leave the phone at an address that fails away from home
        var answer = ServerIdentity.probe(direct, url, id)
        repeat(2) {
            if (answer.first == ProbeResult.UNREACHABLE) {
                delay(700)
                answer = ServerIdentity.probe(direct, url, id)
            }
        }
        val (result, found) = answer
        if (result != ProbeResult.OK || found != id) {
            Log.w(TAG, "the access doesn't reach the server's address, and $url is not it ($result)")
            return@withContext
        }
        withContext(Dispatchers.Main) {
            runCatching {
                val jar = android.webkit.CookieManager.getInstance()
                val secure = if (url.startsWith("https://")) "; Secure" else ""
                for (c in AwayAddress.logins(jar.getCookie(old))) jar.setCookie(url, "$c; Path=/; HttpOnly; SameSite=Strict; Max-Age=${30 * 86_400}$secure")
                jar.flush()
            }
            Prefs.moveServer(app, url)
        }
        Log.i(TAG, "server address changed to $url, the one the access reaches")
        sync()
        EndpointService.sync(app)
        changed()
    }

    /** The server's address when the connection can't reach it (see [AwayAddress]), else null. */
    fun unreachedAddress(): String? {
        val s = server?.toString() ?: return null
        val cfg = store.load() ?: return null
        return s.takeUnless { net.dnsOverride.isNotEmpty() || AwayAddress.reaches(it, cfg) }
    }

    /** The address the connection names for the server, null: it names none. */
    fun namedServer(): String? = store.load()?.let(AwayAddress::named)

    /** Deletes an access that is no longer used on the service; [failed] when that didn't work (away from home). */
    private fun giveBack(old: Access?, failed: () -> Unit = {}) {
        val url = Prefs.awayService(app) ?: return
        if (old != null) scope.launch { if (!Pairing(pairBase, url).giveBack(old)) main.post(failed) }
    }

    /** Removes the connection. [stillOpen] gets the service's address when the access is still listed there. */
    fun remove(stillOpen: (String) -> Unit = {}) {
        val old = store.access
        giveBack(old) { stillOpen(Prefs.awayService(app).orEmpty()) }
        store.clear()
        _summary.value = null
        net.setConfig(null)
        sync()
    }

    fun setMode(m: TunnelMode) {
        store.mode = m
        net.setMode(m)
        main.post { applyWebProxy() }
        changed()
    }

    fun setIdleMinutes(m: Int) {
        store.idleMinutes = m
        net.idleMinutes = m
        changed()
    }

    /** Pi-hole or another DNS server through the tunnel; blank = the configuration's DNS line. */
    fun setDns(text: String): String? = try {
        val list = HomeNetStore.parseDns(text)
        store.dnsOverride = text
        net.dnsOverride = list
        net.closeTunnel()
        net.recheck("DNS changed")
        changed()
        null
    } catch (e: WgConfigException) {
        e.message
    }

    val dnsOverride: String get() = store.dnsOverride
    val idleMinutes: Int get() = store.idleMinutes
    val defaultDns: String get() = store.load()?.dns?.joinToString { it.hostAddress ?: "" }.orEmpty()

    private fun changed() = main.post { listeners.forEach { runCatching { it() } } }

    /** For the web page (Settings → This device) and the native screens. */
    fun statusJson(): JSONObject {
        val st = net.status.value
        return JSONObject()
            .put("configured", net.configured)
            .put("route", if (!net.configured) "none" else st.route.name.lowercase())
            .put("label", label(st, net.configured))
            .put("detail", st.detail?.takeIf { net.configured } ?: JSONObject.NULL)
            .put("network", networkLabel(st.network))
            .put("mode", st.mode.name.lowercase())
            .put("tunnel_up", st.tunnelUp)
    }

    // ---------------------------------------------------------------------------------------
    // The WebView: a proxy for the server's host only, a local SOCKS door (see LocalSocks)

    /** The WebView's proxy as needed now; [then] runs once it is in place (main thread). */
    fun whenWebReady(then: () -> Unit) {
        webWaiting += then
        applyWebProxy()
    }

    private fun applyWebProxy() {
        val s = server
        val want = s?.host?.takeIf { net.configured && net.status.value.mode != TunnelMode.OFF }
        val supported = WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)
        if (!supported || want == proxyOn) {
            if (!proxyApplying) flushWeb()
            return
        }
        if (proxyApplying) return
        proxyApplying = true
        val done = {
            proxyApplying = false
            // the wish may have changed meanwhile
            applyWebProxy()
        }
        try {
            if (want == null) {
                if (WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) ProxyController.getInstance().clearProxyOverride({ it.run() }) { proxyOn = null; Log.i(TAG, "web proxy off"); done() }
                socks?.close()
                socks = null
            } else {
                val door = socks ?: LocalSocks(::webConnect).start().also { socks = it }
                val b = ProxyConfig.Builder()
                if (WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE_REVERSE_BYPASS)) {
                    // only the server through the door; everything else as usual
                    b.addBypassRule(want).setReverseBypassEnabled(true)
                }
                b.addProxyRule("socks5://127.0.0.1:${door.port}")
                if (WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) ProxyController.getInstance().setProxyOverride(b.build(), { it.run() }) { proxyOn = want; Log.i(TAG, "web proxy for $want"); done() }
            }
        } catch (e: Exception) {
            Log.w(TAG, "web proxy", e)
            proxyOn = want
            proxyApplying = false
            flushWeb()
        }
    }

    private fun flushWeb() {
        val list = webWaiting.toList()
        webWaiting.clear()
        list.forEach { it() }
    }

    /**
     * What the WebView's door connects to: the server (its host and port, routed like the rest
     * of the app); other destinations directly unless they are at home (refused).
     */
    private fun webConnect(host: String, port: Int): Socket? {
        val s = server ?: return null
        val sPort = if (s.port != -1) s.port else if (s.scheme == "https") 443 else 80
        if (WebDoor.isServer(host, port, s.host ?: return null, sPort)) {
            val ip = dns.lookup(host).first()
            return socketFactory.createSocket().apply { connect(InetSocketAddress(ip, port), 10_000) }
        }
        val ips = parseIp(host)?.let { listOf(it) } ?: InetAddress.getAllByName(host).toList()
        if (ips.isEmpty() || ips.any { net.isHomeAddress(it) }) return null
        return Socket().apply { connect(InetSocketAddress(ips.first(), port), 10_000) }
    }

    companion object {
        private const val TAG = "HearthAway"

        /** Hearth's name at the pairing service. */
        private const val ZONE = "hearth"

        // direct, never through the tunnel: setting up is for home only
        private val pairBase = OkHttpClient.Builder().callTimeout(10, TimeUnit.SECONDS).build()

        /** The pairing service in an `/api/status` answer: only https (the emulator's host excepted). */
        fun serviceIn(status: String): String? = runCatching { JSONObject(status) }.getOrNull()
            ?.takeUnless { it.isNull("away_service") }?.optString("away_service")?.trimEnd('/')
            ?.takeIf { it.startsWith("https://") || it.startsWith("http://10.0.2.2:") }

        // holds the application context only
        @android.annotation.SuppressLint("StaticFieldLeak")
        @Volatile
        private var instance: AwayNet? = null

        fun get(ctx: Context): AwayNet = instance ?: synchronized(this) {
            instance ?: AwayNet(ctx).also { instance = it }
        }

        fun label(st: HomeNetStatus, configured: Boolean): String = when {
            !configured -> "Not set up"
            st.route == Route.CHECKING -> "Checking the connection…"
            st.route == Route.DIRECT -> "Direct"
            st.route == Route.TUNNEL -> if (st.tunnelUp) "Through WireGuard" else "Through WireGuard (idle)"
            else -> "Offline"
        }

        fun networkLabel(k: NetworkKind) = when (k) {
            NetworkKind.NONE -> "no network"
            NetworkKind.WIFI -> "Wi-Fi"
            NetworkKind.CELLULAR -> "mobile data"
            NetworkKind.ETHERNET -> "Ethernet"
            NetworkKind.OTHER -> "other network"
        }
    }
}

/** Whether an answer from `/api/status` is the paired Hearth server. Pure, for tests. */
object ServerIdentity {
    /** GET [url]/api/status with [client] (direct or through the tunnel) and [judge] it. Blocking. */
    fun probe(client: OkHttpClient, url: String, expected: String?): Pair<ProbeResult, String?> {
        val answer = runCatching {
            client.newCall(Request.Builder().url("$url/api/status").build()).execute().use { r -> r.code to r.body?.string() }
        }.getOrNull()
        return judge(answer?.first, answer?.second, expected)
    }

    /**
     * The route settled on [now] after [was] (null: the first decision): should what waits for
     * the server (the phone's player after an error, its read-ahead, stopped downloads, kept
     * plays) carry on right away? When the server is reachable again, or on the other path
     * (direct ↔ through WireGuard), whose old connections are gone.
     */
    fun carryOn(was: Route?, now: Route): Boolean =
        now != was && (now == Route.DIRECT || now == Route.TUNNEL)

    /**
     * [code]/[body]: the HTTP answer (null: no answer). [expected]: the server's id as the app
     * knows it (null: not known yet, any Hearth will do and teaches it). Returns the verdict and
     * the id the server gave.
     */
    fun judge(code: Int?, body: String?, expected: String?): Pair<ProbeResult, String?> {
        if (code == null || body == null) return ProbeResult.UNREACHABLE to null
        if (code !in 200..299) return (if (code in 500..599) ProbeResult.UNREACHABLE else ProbeResult.WRONG_SERVER) to null
        val j = runCatching { JSONObject(body) }.getOrNull() ?: return ProbeResult.WRONG_SERVER to null
        if (j.optString("name") != "Hearth") return ProbeResult.WRONG_SERVER to null
        val id = j.optString("id").takeIf { it.isNotEmpty() }
        return when {
            expected == null || id == null -> ProbeResult.OK to id
            id == expected -> ProbeResult.OK to id
            else -> ProbeResult.WRONG_SERVER to id
        }
    }
}

/** Whether the server's address works through a connection, and which one does. Pure, for tests. */
object AwayAddress {
    private fun host(url: String) = runCatching { java.net.URI(url).host }.getOrNull()?.removePrefix("[")?.removeSuffix("]")?.lowercase()

    /**
     * A connection that names its server reaches it by that name over https only. Without names an
     * IP must be in the connection's networks, and a name needs a DNS server.
     */
    fun reaches(url: String, cfg: WgConfig): Boolean {
        val h = host(url) ?: return true
        if (cfg.hosts.isNotEmpty()) {
            val u = java.net.URI(url)
            return u.scheme.equals("https", ignoreCase = true) && (u.port == -1 || u.port == 443) && h in cfg.hosts
        }
        val ip = parseIp(h) ?: return cfg.dns.isNotEmpty()
        return cfg.allowedIps.any { it.contains(ip) }
    }

    /** The server's address by the name that came with the connection (the pairing service's), null: none. */
    fun named(cfg: WgConfig): String? = cfg.hosts.keys.minOrNull()?.let { "https://$it" }

    /** The address to use instead of [url]: [named], else the connection's only host at Hearth's [port] (0: not announced). */
    fun better(url: String, cfg: WgConfig, port: Int): String? {
        if (reaches(url, cfg)) return null
        named(cfg)?.let { return it }
        val ip = cfg.allowedIps.singleOrNull()?.takeIf { it.bits == it.address.address.size * 8 }?.address ?: return null
        val h = ip.hostAddress ?: return null
        return "http://${if (ip is java.net.Inet6Address) "[$h]" else h}:${if (port in 1..65535) port else 9330}"
    }

    /** The login cookies in a `Cookie` header. */
    fun logins(cookies: String?): List<String> =
        cookies.orEmpty().split(';').map { it.trim() }.filter { it.startsWith("hearth_session=") || it.startsWith("hearth_key=") }.filterNot { it.endsWith("=") }
}

/** Which connections the WebView's door lets through to the home side. Pure, for tests. */
object WebDoor {
    fun isServer(host: String, port: Int, serverHost: String, serverPort: Int): Boolean {
        fun norm(h: String) = h.trim().removePrefix("[").removeSuffix("]").trimEnd('.').lowercase()
        if (port != serverPort) return false
        val a = norm(host)
        val b = norm(serverHost)
        if (a == b) return true
        // the same IP written differently (IPv6 forms)
        val ia = parseIp(a) ?: return false
        return parseIp(b) == ia
    }
}
