package local.hearth.android

import de.romanozumbe.homenet.HomeNet
import de.romanozumbe.homenet.NetworkKind
import de.romanozumbe.homenet.NetworkState
import de.romanozumbe.homenet.Probe
import de.romanozumbe.homenet.ProbeResult
import de.romanozumbe.homenet.Route
import de.romanozumbe.homenet.TunnelEngine
import de.romanozumbe.homenet.TunnelHandle
import de.romanozumbe.homenet.WgConfig
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okio.Buffer
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.DataInputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/**
 * Access from away with Hearth's own pieces, against fakes on the loopback interface:
 *
 * - a fake Hearth (`/api/status` with its id, a track file with Range like the server's
 *   `/api/tracks/{id}/file`, `/api/me/plays`) on 127.0.0.1;
 * - the home Wi-Fi: a forwarder on 127.0.0.2 (the server's address in the app) to the fake;
 *   "leaving home" closes it, connections included;
 * - the tunnel: a SOCKS5 server with a password standing in for wireguard-go, which reaches
 *   127.0.0.2 like the FRITZ!Box reaches the home network.
 *
 * The probe is the app's ([ServerIdentity.probe]); downloads resume like DownloadService and
 * read-ahead do (Range from what is there), over clients routed like PhoneCache's.
 */
class AwayRouteTest {
    private val loop1 = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
    private val home = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 2))
    private lateinit var hearth: MockWebServer
    private var other: MockWebServer? = null
    private lateinit var wifi: Forwarder
    private lateinit var socks: ServerSocket
    private val proxied = AtomicInteger()
    private val plays = AtomicInteger()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val network = MutableStateFlow(NetworkState(NetworkKind.WIFI, 1))
    private val track = ByteArray(2 shl 20) { (it * 7 + it / 1000).toByte() }
    private val tmp = File(System.getProperty("java.io.tmpdir"), "away-route-${System.nanoTime()}").apply { mkdirs() }
    private var engineUp = true
    private var throttle = false
    private val serverUrl get() = "http://127.0.0.2:${wifi.port}"

    private fun key(b: Int) = Base64.getEncoder().encodeToString(ByteArray(32) { b.toByte() })

    private val conf = WgConfig.parse(
        """
        [Interface]
        PrivateKey = ${key(1)}
        Address = 192.168.178.201/24
        DNS = 192.168.178.1
        [Peer]
        PublicKey = ${key(2)}
        AllowedIPs = 192.168.178.0/24, 0.0.0.0/0
        Endpoint = home.example:51820
        """.trimIndent(),
    )

    private fun fakeHearth(id: String) = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path ?: ""
                return when {
                    path == "/api/status" -> MockResponse().setBody("""{"name":"Hearth","id":"$id","authorized":false,"library":null}""")
                    path == "/api/tracks/1/file" -> {
                        val from = request.getHeader("Range")?.removePrefix("bytes=")?.substringBefore('-')?.toIntOrNull() ?: 0
                        val body = Buffer().write(track, from, track.size - from)
                        MockResponse().setResponseCode(if (from > 0) 206 else 200)
                            .apply { if (from > 0) setHeader("Content-Range", "bytes $from-${track.size - 1}/${track.size}") }
                            .setBody(body)
                            .apply { if (throttle) throttleBody(64 * 1024, 50, TimeUnit.MILLISECONDS) }
                    }
                    path == "/api/me/plays" && request.method == "POST" -> MockResponse().also { plays.incrementAndGet() }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        start(loop1, 0)
    }

    /**
     * The home network: 127.0.0.2:port → [target]. Down (left home), it drops open connections
     * and refuses new ones (closes them at once); it is never bound twice.
     */
    private inner class Forwarder {
        private val ss = ServerSocket(0, 50, home)
        val port: Int get() = ss.localPort
        private val open = CopyOnWriteArrayList<Socket>()

        @Volatile var target = 0

        /** The path hangs (Wi-Fi still there, home unreachable): open connections stall, nothing is closed. */
        @Volatile var frozen = false

        @Volatile var up = true
            set(v) {
                field = v
                if (!v) open.forEach { runCatching { it.close() } }
            }

        init {
            thread(isDaemon = true) {
                while (!ss.isClosed) {
                    val c = runCatching { ss.accept() }.getOrNull() ?: break
                    if (!up) { runCatching { c.setSoLinger(true, 0); c.close() }; continue }
                    val u = runCatching { Socket(loop1, target) }.getOrNull()
                    if (u == null) { c.close(); continue }
                    open += c
                    open += u
                    thread(isDaemon = true) { runCatching { pipe(c, u) }; runCatching { u.close() } }
                    thread(isDaemon = true) { runCatching { pipe(u, c) }; runCatching { c.close() } }
                }
            }
        }

        private fun pipe(from: Socket, to: Socket) {
            val buf = ByteArray(16 * 1024)
            val inp = from.getInputStream()
            val out = to.getOutputStream()
            while (true) {
                val n = inp.read(buf)
                if (n < 0) break
                while (frozen) Thread.sleep(50)
                out.write(buf, 0, n)
            }
        }

        /** The home path hangs: open connections stall, new ones are refused (never comes back). */
        fun hang() {
            frozen = true
            ss.close()
        }

        fun close() {
            frozen = false
            up = false
            ss.close()
        }
    }

    private inner class FakeHandle : TunnelHandle {
        override val proxyPort get() = socks.localPort
        override val proxyUser = "hearth"
        override val proxyPassword = "per-tunnel-secret"
        override fun resolve(host: String, timeoutMs: Int) = emptyList<InetAddress>()
        override fun setEndpoint(endpoint: InetSocketAddress) {}
        override fun rebind() {}
        override fun lastHandshake() = 1L
        override fun rxBytes() = 0L
        override fun txBytes() = 0L
        override fun idleMillis() = 0L
        override fun close() {}
    }

    private val engine = TunnelEngine { _, _, _ -> if (!engineUp) throw IOException("handshake did not complete") else FakeHandle() }

    /** The FRITZ!Box: authenticated SOCKS5, reaches the home network (127.0.0.2 → the fake). */
    private fun serveSocks(c: Socket) = c.use {
        val inp = DataInputStream(c.getInputStream())
        val out = c.getOutputStream()
        inp.readByte()
        inp.readFully(ByteArray(inp.readByte().toInt()))
        out.write(byteArrayOf(5, 2))
        inp.readByte()
        val u = String(ByteArray(inp.readByte().toInt()).also(inp::readFully))
        val p = String(ByteArray(inp.readByte().toInt()).also(inp::readFully))
        if (u != "hearth" || p != "per-tunnel-secret") return out.write(byteArrayOf(1, 1))
        out.write(byteArrayOf(1, 0))
        val head = ByteArray(4).also(inp::readFully)
        val ip = InetAddress.getByAddress(ByteArray(if (head[3].toInt() == 1) 4 else 16).also(inp::readFully))
        val port = inp.readUnsignedShort()
        // through the tunnel the home address is always the real home (our Hearth)
        val up = if (ip == home) Socket(loop1, hearth.port) else Socket(ip, port)
        out.write(byteArrayOf(5, 0, 0, 1, 0, 0, 0, 0, 0, 0))
        proxied.incrementAndGet()
        val t = thread { runCatching { up.getInputStream().copyTo(out) }; runCatching { c.shutdownOutput() } }
        runCatching { inp.copyTo(up.getOutputStream()) }
        runCatching { up.shutdownOutput() }
        t.join(20_000)
        up.close()
    }

    private lateinit var net: HomeNet
    private val base = OkHttpClient.Builder().retryOnConnectionFailure(false).build()
    private var expectedId: String? = "hearth-1"
    private val routes = CopyOnWriteArrayList<Route>()

    @Before
    fun setUp() {
        hearth = fakeHearth("hearth-1")
        wifi = Forwarder().apply { target = hearth.port }
        socks = ServerSocket(0, 50, loop1)
        thread(isDaemon = true) {
            while (!socks.isClosed) {
                val c = runCatching { socks.accept() }.getOrNull() ?: break
                thread(isDaemon = true) { runCatching { serveSocks(c) } }
            }
        }
        val probe = Probe { router, timeoutMs ->
            val c = net.client(base, router).newBuilder()
                .connectTimeout(timeoutMs, TimeUnit.MILLISECONDS).readTimeout(timeoutMs, TimeUnit.MILLISECONDS).build()
            withContext(Dispatchers.IO) { ServerIdentity.probe(c, serverUrl, expectedId).first }
        }
        net = HomeNet(scope, engine, probe, network, resolveEndpoint = { _, port -> InetSocketAddress(loop1, port) })
        net.setServerHosts(listOf("127.0.0.2"))
        net.setConfig(conf)
        scope.launch { net.status.collect { if (it.route != Route.CHECKING && routes.lastOrNull() != it.route) routes += it.route } }
    }

    @After
    fun tearDown() {
        net.stop()
        scope.cancel()
        wifi.close()
        socks.close()
        hearth.shutdown()
        other?.shutdown()
        tmp.deleteRecursively()
    }

    private fun waitRoute(r: Route, ms: Long = 15_000): Route {
        val end = System.currentTimeMillis() + ms
        while (System.currentTimeMillis() < end) {
            val now = net.status.value.route
            if (now == r) return now
            Thread.sleep(50)
        }
        return net.status.value.route
    }

    /** Routed like the app's clients (PhoneCache.http, HearthClient). */
    private fun appClient() = net.install(OkHttpClient.Builder()).connectTimeout(3, TimeUnit.SECONDS).readTimeout(10, TimeUnit.SECONDS).build()

    /** DownloadService.fetchTrack's loop: resume from the .part with Range, retry on errors. */
    private fun download(http: OkHttpClient, onBytes: (Long) -> Unit = {}): ByteArray {
        val part = File(tmp, "1.flac.part")
        var attempt = 0
        while (true) {
            val have = if (part.isFile) part.length() else 0L
            val req = Request.Builder().url("$serverUrl/api/tracks/1/file").apply { if (have > 0) header("Range", "bytes=$have-") }.build()
            try {
                http.newCall(req).execute().use { r ->
                    if (!r.isSuccessful) throw IOException("HTTP ${r.code}")
                    FileOutputStream(part, r.code == 206 && have > 0).use { out ->
                        val src = r.body!!.byteStream()
                        val buf = ByteArray(16 * 1024)
                        while (true) {
                            val n = src.read(buf)
                            if (n < 0) break
                            out.write(buf, 0, n)
                            onBytes(part.length())
                        }
                    }
                }
                if (part.length() == track.size.toLong()) return part.readBytes()
            } catch (e: IOException) {
                if (++attempt > 10) throw e
                Thread.sleep(1000)
            }
        }
    }

    @Test
    fun atHomeDirect() {
        net.start()
        assertEquals(Route.DIRECT, waitRoute(Route.DIRECT))
        assertArrayEquals(track, download(appClient()))
        assertEquals("nothing through the tunnel at home", 0, proxied.get())
    }

    @Test
    fun awayThroughTheTunnel() {
        wifi.up = false
        net.start()
        assertEquals(Route.TUNNEL, waitRoute(Route.TUNNEL))
        val before = proxied.get()
        assertArrayEquals(track, download(appClient()))
        assertTrue("the track came through the tunnel", proxied.get() > before)
        // kept plays are sent through the tunnel too (PhonePlays)
        appClient().newCall(Request.Builder().url("$serverUrl/api/me/plays").post("{}".toRequestBody()).build()).execute().close()
        assertEquals(1, plays.get())
    }

    @Test
    fun anotherHearthAtTheHomeAddressIsNotOurs() {
        // in a foreign Wi-Fi something else answers at the server's address
        val stranger = fakeHearth("someone-else").also { other = it }
        wifi.target = stranger.port
        net.start()
        assertEquals(Route.TUNNEL, waitRoute(Route.TUNNEL))
    }

    @Test
    fun leavingHomeMidDownloadResumesThroughTheTunnel() {
        throttle = true
        net.start()
        assertEquals(Route.DIRECT, waitRoute(Route.DIRECT))
        var left = false
        val got = download(appClient()) { n ->
            if (!left && n > 256 * 1024) {
                left = true
                // walked out of the Wi-Fi: the open connection breaks, the phone is on mobile data
                wifi.up = false
                network.value = NetworkState(NetworkKind.CELLULAR, 2)
            }
        }
        assertTrue(left)
        assertArrayEquals("resumed at its position, whole and intact", track, got)
        assertEquals(Route.TUNNEL, net.status.value.route)
        assertTrue(proxied.get() > 0)
        assertTrue("direct, then through WireGuard: $routes", routes.indexOf(Route.DIRECT) < routes.indexOf(Route.TUNNEL))
    }

    @Test
    fun aHangingHomePathIsCutWhenTheRouteChanges() {
        throttle = true
        net.start()
        assertEquals(Route.DIRECT, waitRoute(Route.DIRECT))
        // the app's client reads with a long timeout (PhoneCache: 30 s); the route change must not wait for it
        val http = net.install(OkHttpClient.Builder()).connectTimeout(3, TimeUnit.SECONDS).readTimeout(60, TimeUnit.SECONDS).build()
        var hung = false
        val t0 = System.currentTimeMillis()
        val got = download(http) { n ->
            if (!hung && n > 256 * 1024) {
                hung = true
                wifi.hang()
                // something else of the app connects meanwhile (the page, the event stream) and fails
                thread { runCatching { http.newCall(Request.Builder().url("$serverUrl/api/status").build()).execute().close() } }
            }
        }
        val secs = (System.currentTimeMillis() - t0) / 1000
        assertArrayEquals(track, got)
        assertEquals(Route.TUNNEL, net.status.value.route)
        assertTrue("resumed through the tunnel within seconds, not after the read timeout ($secs s)", secs < 20)
    }

    @Test
    fun backHomeGoesDirectAgain() {
        wifi.up = false
        net.start()
        assertEquals(Route.TUNNEL, waitRoute(Route.TUNNEL))
        wifi.up = true
        network.value = NetworkState(NetworkKind.WIFI, 2) // joined the home Wi-Fi
        assertEquals(Route.DIRECT, waitRoute(Route.DIRECT))
        val before = proxied.get()
        assertArrayEquals(track, download(appClient()))
        assertEquals(before, proxied.get())
    }

    @Test
    fun offlineThenTheTunnelComesBack() {
        wifi.up = false
        engineUp = false
        net.start()
        assertEquals(Route.OFFLINE, waitRoute(Route.OFFLINE))
        // what the app does while offline: the request fails (the offline list opens, plays stay kept)
        val failed = runCatching { appClient().newCall(Request.Builder().url("$serverUrl/api/status").build()).execute().close() }.isFailure
        assertTrue(failed)
        engineUp = true
        net.recheck("test")
        assertEquals(Route.TUNNEL, waitRoute(Route.TUNNEL))
        assertTrue(ServerIdentity.carryOn(Route.OFFLINE, Route.TUNNEL))
        assertArrayEquals(track, download(appClient()))
    }

    @Test
    fun mobileDataUsesTheTunnelAndStaysMobileData() {
        wifi.up = false
        network.value = NetworkState(NetworkKind.CELLULAR, 3)
        net.start()
        assertEquals(Route.TUNNEL, waitRoute(Route.TUNNEL))
        // the tunnel is inside the app: the phone's network stays mobile data ("Download only on Wi-Fi" waits)
        assertEquals(NetworkKind.CELLULAR, net.status.value.network)
        assertTrue(net.status.value.away)
    }
}
