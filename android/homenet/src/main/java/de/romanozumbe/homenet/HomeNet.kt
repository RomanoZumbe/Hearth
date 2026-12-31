package de.romanozumbe.homenet

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.ConnectionPool
import okhttp3.OkHttpClient
import java.io.IOException
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.concurrent.ConcurrentHashMap

/** The phone's default network, as far as the route decision cares. */
enum class NetworkKind { NONE, WIFI, CELLULAR, ETHERNET, OTHER }

/** A default network; [id] changes when the phone switches networks of the same kind. */
data class NetworkState(val kind: NetworkKind, val id: Long = 0)

/** How the app reaches its server right now. */
enum class Route { CHECKING, DIRECT, TUNNEL, OFFLINE }

/** The user's choice: automatic, always through the tunnel (testing at home), never. */
enum class TunnelMode { AUTO, ALWAYS, OFF }

enum class ProbeResult { OK, WRONG_SERVER, UNREACHABLE }

/**
 * Checks the app's server through [router] (direct or through the tunnel): the app builds an
 * HTTP client with [HomeNet.client] and verifies the server's identity.
 */
fun interface Probe {
    suspend fun probe(router: HomeRouter, timeoutMs: Long): ProbeResult
}

data class HomeNetStatus(
    val route: Route = Route.CHECKING,
    val network: NetworkKind = NetworkKind.NONE,
    val mode: TunnelMode = TunnelMode.AUTO,
    val configured: Boolean = false,
    val tunnelUp: Boolean = false,
    /** Seconds since epoch of the newest WireGuard handshake (0 = none). */
    val lastHandshake: Long = 0,
    val rxBytes: Long = 0,
    val txBytes: Long = 0,
    /** Short reason for the current route (settings screen). */
    val detail: String? = null,
) {
    /** "Unterwegs": over the tunnel or on mobile data (adaptive quality). */
    val away: Boolean get() = route == Route.TUNNEL || network == NetworkKind.CELLULAR
}

/**
 * Decides how the app reaches its home server and provides the routing for OkHttp:
 *
 * - on start, on every change of the default network, after failed connections and on [recheck]:
 *   probe the server directly (≈1.5 s, identity checked by the [Probe]) → [Route.DIRECT];
 *   otherwise bring the WireGuard tunnel up and probe through it → [Route.TUNNEL], else
 *   [Route.OFFLINE]. On mobile data the tunnel is started at the same time as the direct probe.
 * - only home destinations (the server's addresses, AllowedIPs without default routes, names
 *   resolved through the tunnel) go through the tunnel; everything else stays direct.
 * - the tunnel goes down after [idleMinutes] without traffic and comes back on the next request.
 *
 * App-neutral: the app supplies the probe, the server host(s) and the configuration.
 */
class HomeNet(
    private val scope: CoroutineScope,
    private val engine: TunnelEngine,
    private val probe: Probe,
    private val network: StateFlow<NetworkState>,
    /** Resolves the WireGuard endpoint with the system resolver (outside the tunnel). */
    private val resolveEndpoint: suspend (String, Int) -> InetSocketAddress? = ::systemResolve,
    private val io: CoroutineDispatcher = Dispatchers.IO,
    private val log: (String) -> Unit = {},
    private val directTimeoutMs: Long = 1_500,
    private val tunnelTimeoutMs: Long = 5_000,
) {
    private val _status = MutableStateFlow(HomeNetStatus())
    val status: StateFlow<HomeNetStatus> = _status

    @Volatile
    private var config: WgConfig? = null

    @Volatile
    private var handle: TunnelHandle? = null
    private val tunnelLock = Any()

    @Volatile
    var idleMinutes: Int = 5

    /** DNS servers used through the tunnel instead of the configuration's `DNS` line. */
    @Volatile
    var dnsOverride: List<InetAddress> = emptyList()

    @Volatile
    private var serverHosts: Set<String> = emptySet()
    private val tunnelIps = ConcurrentHashMap.newKeySet<InetAddress>()

    /** Open direct connections to home destinations: cut when the route leaves DIRECT. */
    private val directHome: MutableSet<java.net.Socket> = java.util.Collections.newSetFromMap(java.util.WeakHashMap())

    /** All clients from [install] share this pool: it is emptied when the route changes. */
    val connectionPool = ConnectionPool()

    private val triggers = Channel<String>(Channel.CONFLATED)
    private var loop: Job? = null

    @Volatile
    private var lastFailureCheck = 0L

    val configured: Boolean get() = config != null

    /** Starts watching the network; the first check runs right away. */
    fun start() {
        if (loop != null) return
        loop = scope.launch {
            triggers.trySend("Start")
            launch {
                // The current network is checked by "Start"; every later one is a change.
                network.drop(1).collect { n ->
                    _status.update { it.copy(network = n.kind) }
                    handle?.let { h -> withContext(io) { refreshEndpoint(h) } }
                    triggers.trySend("network changed")
                }
            }
            launch { idleLoop() }
            launch { stallLoop() }
            var backoff = 0
            for (reason in triggers) {
                val route = evaluate(reason)
                backoff = if (route == Route.OFFLINE) backoff + 1 else 0
                if (route == Route.OFFLINE) {
                    // Keep trying while the app runs: 15 s, 30 s, 60 s, … at most 2 min.
                    val wait = (15_000L shl (backoff - 1).coerceAtMost(3)).coerceAtMost(120_000)
                    launch {
                        delay(wait)
                        if (_status.value.route == Route.OFFLINE) triggers.trySend("retry")
                    }
                }
            }
        }
    }

    fun stop() {
        loop?.cancel()
        loop = null
        closeTunnel()
        // An app may stop in between: the old decision must not be taken for a new one.
        _status.update { it.copy(route = Route.CHECKING, detail = null) }
    }

    /** The configuration to use (null = none: direct only). Re-checks the route. */
    fun setConfig(c: WgConfig?) {
        config = c
        closeTunnel()
        _status.update { it.copy(configured = c != null) }
        recheck("new configuration")
    }

    fun setMode(mode: TunnelMode) {
        if (_status.value.mode == mode) return
        _status.update { it.copy(mode = mode) }
        recheck("mode changed")
    }

    /** The host names/IPs of the app's server (always routed home). */
    fun setServerHosts(hosts: Collection<String>) {
        serverHosts = hosts.map { it.lowercase() }.toSet()
    }

    fun recheck(reason: String = "manual") {
        triggers.trySend(reason)
    }

    /** Fresh counters and handshake time for the settings screen. */
    fun refreshStats() {
        val h = handle
        _status.update {
            if (h == null) it.copy(tunnelUp = false) else it.copy(tunnelUp = true, lastHandshake = h.lastHandshake(), rxBytes = h.rxBytes(), txBytes = h.txBytes())
        }
    }

    // ---------------------------------------------------------------------------------------
    // Decision

    internal suspend fun evaluate(reason: String): Route {
        val net = network.value.kind
        val cfg = config
        val mode = _status.value.mode
        log("checking the route ($reason, network $net, mode $mode)")
        _status.update { it.copy(network = net) }
        setRoute(Route.CHECKING, null)
        if (net == NetworkKind.NONE) {
            closeTunnel()
            return setRoute(Route.OFFLINE, tx("Kein Netzwerk", "No network"))
        }
        val useTunnel = cfg != null && mode != TunnelMode.OFF
        if (useTunnel && mode == TunnelMode.ALWAYS) return viaTunnel()
        if (!useTunnel) {
            closeTunnel()
            return when (probe.probe(directRouter, directTimeoutMs)) {
                ProbeResult.OK -> setRoute(Route.DIRECT, tx("Im Heimnetz", "At home"))
                ProbeResult.WRONG_SERVER -> setRoute(Route.OFFLINE, tx("Unter der Adresse antwortet ein anderer Server", "A different server answers at this address"))
                ProbeResult.UNREACHABLE -> setRoute(Route.OFFLINE, if (cfg == null) tx("Server nicht erreichbar (kein WireGuard eingerichtet)", "Server not reachable (WireGuard not set up)") else tx("Server nicht erreichbar (WireGuard aus)", "Server not reachable (WireGuard off)"))
            }
        }
        if (net == NetworkKind.CELLULAR) {
            // Mobile data: the tunnel is likely needed; start it while the direct probe runs.
            val direct = coroutineScope {
                val starting = async(io) { runCatching { ensureTunnel() } }
                val d = probe.probe(directRouter, directTimeoutMs)
                starting.await()
                d
            }
            if (direct == ProbeResult.OK) {
                closeTunnel()
                return setRoute(Route.DIRECT, tx("Direkt erreichbar", "Reachable directly"))
            }
            return viaTunnel()
        }
        if (probe.probe(directRouter, directTimeoutMs) == ProbeResult.OK) {
            closeTunnel()
            return setRoute(Route.DIRECT, tx("Im Heimnetz", "At home"))
        }
        return viaTunnel()
    }

    private suspend fun viaTunnel(): Route {
        try {
            withContext(io) { ensureTunnel() }
        } catch (e: IOException) {
            closeTunnel()
            return setRoute(Route.OFFLINE, "WireGuard: ${e.message}")
        }
        // The first handshake may need a retry (wireguard-go resends after 5 s).
        repeat(2) {
            when (probe.probe(tunnelRouter, tunnelTimeoutMs)) {
                ProbeResult.OK -> {
                    refreshStats()
                    return setRoute(Route.TUNNEL, tx("Über WireGuard", "Through WireGuard"))
                }
                ProbeResult.WRONG_SERVER -> {
                    closeTunnel()
                    return setRoute(Route.OFFLINE, tx("Über WireGuard antwortet ein anderer Server", "A different server answers through WireGuard"))
                }
                ProbeResult.UNREACHABLE -> Unit
            }
        }
        closeTunnel()
        return setRoute(Route.OFFLINE, tx("Server auch über WireGuard nicht erreichbar", "Server not reachable, not even through WireGuard"))
    }

    private fun setRoute(route: Route, detail: String?): Route {
        val old = _status.value.route
        _status.update { it.copy(route = route, detail = detail, tunnelUp = handle != null) }
        if (route != old && route != Route.CHECKING) {
            log("Route: $route")
            // Pooled connections belong to the old route.
            connectionPool.evictAll()
            // Direct transfers that are still open (a download, the player, an event stream) may
            // hang on a path that is gone until their read timeout: cut them, so they retry on the
            // new route at once. (Tunnel connections end with the tunnel when going direct.)
            if (route != Route.DIRECT) cutDirect()
        }
        return route
    }

    // ---------------------------------------------------------------------------------------
    // Tunnel

    /** Starts the tunnel if it is down. Blocking. */
    fun ensureTunnel(): TunnelHandle {
        handle?.let { return it }
        synchronized(tunnelLock) {
            handle?.let { return it }
            val cfg = config ?: throw IOException(tx("keine Konfiguration", "no configuration"))
            val endpoint = runBlocking { resolveEndpoint(cfg.endpointHost, cfg.endpointPort) }
                ?: throw IOException(tx("${cfg.endpointHost} nicht auflösbar", "cannot resolve ${cfg.endpointHost}"))
            val dns = dnsOverride.ifEmpty { cfg.dns }
            val h = engine.start(cfg, endpoint, dns)
            handle = h
            log("WireGuard up")
            _status.update { it.copy(tunnelUp = true) }
            return h
        }
    }

    fun closeTunnel() {
        val h = synchronized(tunnelLock) { handle.also { handle = null } } ?: return
        runCatching { h.close() }
        tunnelIps.clear()
        connectionPool.evictAll()
        log("WireGuard down")
        _status.update { it.copy(tunnelUp = false) }
    }

    private fun cutDirect() {
        val open = synchronized(directHome) { directHome.toList().also { directHome.clear() } }
        if (open.isNotEmpty()) log("closing ${open.size} direct connection(s) of the old route")
        open.forEach { runCatching { it.close() } }
    }

    private suspend fun refreshEndpoint(h: TunnelHandle) {
        val cfg = config ?: return
        resolveEndpoint(cfg.endpointHost, cfg.endpointPort)?.let(h::setEndpoint)
        h.rebind()
    }

    /**
     * A dead tunnel (the router restarted, its uplink is gone) doesn't fail connections, it lets
     * them wait: requests go into the tunnel and nothing comes back. When something was sent
     * after the last answer and no answer came for [STALL_MS], re-check now (the probe through
     * the tunnel decides) instead of waiting for every connection's read timeout. The counters
     * are the app's payload through the proxy (no keepalives or handshakes); a probe that gets
     * through counts as an answer.
     */
    private suspend fun stallLoop() {
        var lastRx = -1L
        var txAtAnswer = -1L
        var quietMs = 0L
        while (true) {
            delay(STALL_CHECK_MS)
            val h = handle
            if (h == null || _status.value.route != Route.TUNNEL) {
                lastRx = -1
                quietMs = 0
                continue
            }
            val rx = h.rxBytes()
            val tx = h.txBytes()
            if (rx != lastRx) {
                lastRx = rx
                txAtAnswer = tx
                quietMs = 0
            } else if (tx > txAtAnswer) {
                quietMs += STALL_CHECK_MS
            }
            if (quietMs >= STALL_MS) {
                quietMs = 0
                txAtAnswer = tx
                log("tunnel stalled: no answer for ${STALL_MS / 1000} s")
                recheck("tunnel stalled")
            }
        }
    }

    private suspend fun idleLoop() {
        while (true) {
            delay(30_000)
            val h = handle ?: continue
            refreshStats()
            val idleLimit = idleMinutes.coerceAtLeast(1) * 60_000L
            if (_status.value.mode != TunnelMode.ALWAYS && h.idleMillis() > idleLimit) {
                log("WireGuard idle (unused for $idleMinutes min)")
                closeTunnel()
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Routing

    private fun isHomeName(host: String): Boolean {
        val h = host.lowercase().trimEnd('.')
        if (h in serverHosts || hostsOf(h) != null) return true
        if (!h.contains('.')) return true
        val domains = (config?.searchDomains.orEmpty() + HOME_SUFFIXES)
        return domains.any { h == it || h.endsWith(".$it") }
    }

    fun isHomeAddress(ip: InetAddress): Boolean {
        if (ip in tunnelIps) return true
        if (serverHosts.any { parseIp(it) == ip }) return true
        return config?.homeRoutes?.any { it.contains(ip) } == true
    }

    private fun awaitDecision(): Route {
        val now = _status.value.route
        if (now != Route.CHECKING) return now
        // Not started (not paired yet): plain direct connections.
        if (loop == null) return Route.DIRECT
        return runBlocking { withTimeoutOrNull(DECISION_WAIT_MS) { status.first { it.route != Route.CHECKING }.route } } ?: Route.CHECKING
    }

    private fun proxyOf(h: TunnelHandle) = ProxyTarget(h.proxyPort, h.proxyUser, h.proxyPassword)

    /** The router the app's clients use (see [install]). */
    val router: HomeRouter = object : HomeRouter {
        override fun proxyFor(address: InetAddress): ProxyTarget? {
            if (!isHomeAddress(address)) return null
            if (awaitDecision() != Route.TUNNEL) return null
            return try {
                proxyOf(ensureTunnel())
            } catch (e: IOException) {
                null
            }
        }

        override fun lookup(host: String): List<InetAddress>? {
            if (!isHomeName(host)) return null
            if (awaitDecision() != Route.TUNNEL) return null
            return tunnelLookup(host)
        }

        override fun connected(address: InetAddress, socket: java.net.Socket, proxied: Boolean) {
            if (!proxied && isHomeAddress(address)) synchronized(directHome) { directHome.add(socket) }
        }

        override fun connectFailed(address: InetAddress) {
            if (!isHomeAddress(address) || _status.value.route == Route.CHECKING) return
            val now = System.currentTimeMillis()
            if (now - lastFailureCheck < FAILURE_DEBOUNCE_MS) return
            lastFailureCheck = now
            recheck("connection failed")
        }
    }

    /** Addresses the pairing service gave along: an app's zone reaches no DNS server. */
    private fun hostsOf(host: String): List<InetAddress>? = config?.hosts?.get(host.lowercase().trimEnd('.'))

    private fun tunnelLookup(host: String): List<InetAddress> {
        hostsOf(host)?.let { return it }
        val h = try {
            ensureTunnel()
        } catch (e: IOException) {
            return emptyList()
        }
        return h.resolve(host, 3_000).also(tunnelIps::addAll)
    }

    /** Always direct (the direct probe). */
    val directRouter: HomeRouter = object : HomeRouter {
        override fun proxyFor(address: InetAddress): ProxyTarget? = null
        override fun lookup(host: String): List<InetAddress>? = null
    }

    /** Home destinations always through the tunnel (the tunnel probe). */
    val tunnelRouter: HomeRouter = object : HomeRouter {
        override fun proxyFor(address: InetAddress): ProxyTarget? = if (isHomeAddress(address)) handle?.let(::proxyOf) else null
        override fun lookup(host: String): List<InetAddress>? = if (isHomeName(host)) tunnelLookup(host) else null
    }

    /** Routes [builder]'s connections through this HomeNet. */
    fun install(builder: OkHttpClient.Builder): OkHttpClient.Builder = builder
        .connectionPool(connectionPool)
        .socketFactory(HomeNetSocketFactory(router))
        .dns(HomeNetDns(router))

    /** A client like [base] with a fixed [r] and its own pool (probes). */
    fun client(base: OkHttpClient, r: HomeRouter): OkHttpClient = base.newBuilder()
        .connectionPool(ConnectionPool())
        .socketFactory(HomeNetSocketFactory(r))
        .dns(HomeNetDns(r))
        .build()

    companion object {
        private const val DECISION_WAIT_MS = 12_000L
        private const val FAILURE_DEBOUNCE_MS = 5_000L
        private const val STALL_CHECK_MS = 5_000L
        private const val STALL_MS = 20_000L

        /** Common names of home networks resolved through the tunnel's DNS. */
        val HOME_SUFFIXES = listOf("fritz.box", "home.arpa", "lan", "internal", "home")

        /** System resolver, IPv4 first (works through CLAT on IPv6-only mobile networks). */
        suspend fun systemResolve(host: String, port: Int): InetSocketAddress? = withContext(Dispatchers.IO) {
            parseIp(host)?.let { return@withContext InetSocketAddress(it, port) }
            val all = try {
                InetAddress.getAllByName(host).toList()
            } catch (e: IOException) {
                emptyList()
            }
            (all.firstOrNull { it is Inet4Address } ?: all.firstOrNull())?.let { InetSocketAddress(it, port) }
        }
    }
}
