package de.romanozumbe.homenet

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.Base64

@OptIn(ExperimentalCoroutinesApi::class)
class HomeNetTest {
    private fun key(b: Int) = Base64.getEncoder().encodeToString(ByteArray(32) { b.toByte() })

    private val conf = WgConfig.parse(
        """
        [Interface]
        PrivateKey = ${key(1)}
        Address = 192.168.43.201/24
        DNS = 192.168.43.53, fritz.box
        [Peer]
        PublicKey = ${key(2)}
        AllowedIPs = 192.168.43.0/24, 0.0.0.0/0
        Endpoint = home.example:51820
        """.trimIndent(),
    )

    private class FakeHandle : TunnelHandle {
        var closed = false
        var idle = 0L
        var endpoints = mutableListOf<InetSocketAddress>()
        var rebinds = 0
        override val proxyPort = 1080
        override val proxyUser = "u"
        override val proxyPassword = "p"
        override fun resolve(host: String, timeoutMs: Int) = if (host == "server.fritz.box") listOf(InetAddress.getByName("192.168.43.72")) else emptyList()
        override fun setEndpoint(endpoint: InetSocketAddress) {
            endpoints += endpoint
        }
        override fun rebind() {
            rebinds++
        }
        override fun lastHandshake() = 1L
        var rx = 10L
        var tx = 20L
        override fun rxBytes() = rx
        override fun txBytes() = tx
        override fun idleMillis() = idle
        override fun close() {
            closed = true
        }
    }

    private class FakeEngine : TunnelEngine {
        val handles = mutableListOf<FakeHandle>()
        var fail = false
        var lastDns: List<InetAddress> = emptyList()
        override fun start(config: WgConfig, endpoint: InetSocketAddress, dns: List<InetAddress>): TunnelHandle {
            if (fail) throw IOException("kaputt")
            lastDns = dns
            return FakeHandle().also(handles::add)
        }
        val open get() = handles.count { !it.closed }
    }

    private inner class Setup(
        val scope: TestScope,
        var direct: ProbeResult = ProbeResult.OK,
        var tunnel: ProbeResult = ProbeResult.OK,
        kind: NetworkKind = NetworkKind.WIFI,
        val directDelay: Long = 0,
        endpointOk: Boolean = true,
    ) {
        val engine = FakeEngine()
        val network = MutableStateFlow(NetworkState(kind, 1))
        val probes = mutableListOf<String>()
        lateinit var net: HomeNet
        val dispatcher = StandardTestDispatcher(scope.testScheduler)

        init {
            net = HomeNet(
                scope = scope.backgroundScope,
                engine = engine,
                probe = { router, _ ->
                    if (router === net.directRouter) {
                        probes += "direct"
                        delay(directDelay)
                        direct
                    } else {
                        probes += "tunnel"
                        tunnel
                    }
                },
                network = network,
                resolveEndpoint = { _, port -> if (endpointOk) InetSocketAddress(InetAddress.getByName("203.0.113.7"), port) else null },
                io = dispatcher,
            )
            net.setServerHosts(listOf("192.168.43.72"))
        }
    }

    @Test
    fun homeWifiGoesDirectWithoutTunnel() = runTest {
        val s = Setup(this)
        s.net.setConfig(conf)
        assertEquals(Route.DIRECT, s.net.evaluate("test"))
        assertEquals(listOf("direct"), s.probes)
        assertTrue(s.engine.handles.isEmpty())
        assertFalse(s.net.status.value.away)
    }

    @Test
    fun foreignWifiFallsBackToTunnel() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE)
        s.net.setConfig(conf)
        assertEquals(Route.TUNNEL, s.net.evaluate("test"))
        assertEquals(listOf("direct", "tunnel"), s.probes)
        assertEquals(1, s.engine.open)
        assertTrue(s.net.status.value.away)
        assertTrue(s.net.status.value.tunnelUp)
        // DNS from the configuration's DNS line (IPs only).
        assertEquals(listOf(InetAddress.getByName("192.168.43.53")), s.engine.lastDns)
    }

    @Test
    fun anotherServerAtTheSameAddressIsNotHome() = runTest {
        val s = Setup(this, direct = ProbeResult.WRONG_SERVER)
        s.net.setConfig(conf)
        assertEquals(Route.TUNNEL, s.net.evaluate("test"))
    }

    @Test
    fun cellularStartsTunnelAlongsideDirectProbe() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE, kind = NetworkKind.CELLULAR, directDelay = 1_500)
        s.net.setConfig(conf)
        assertEquals(Route.TUNNEL, s.net.evaluate("test"))
        assertEquals(1, s.engine.handles.size)
        assertEquals(listOf("direct", "tunnel"), s.probes)
    }

    @Test
    fun cellularWithReachableServerStaysDirect() = runTest {
        val s = Setup(this, direct = ProbeResult.OK, kind = NetworkKind.CELLULAR)
        s.net.setConfig(conf)
        assertEquals(Route.DIRECT, s.net.evaluate("test"))
        assertEquals(0, s.engine.open) // started in parallel, closed again
        assertTrue(s.net.status.value.away) // mobile data: adaptive quality still applies
    }

    @Test
    fun withoutConfigUnreachableIsOffline() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE)
        assertEquals(Route.OFFLINE, s.net.evaluate("test"))
        assertTrue(s.net.status.value.detail!!.contains("not set up"))
        assertTrue(s.engine.handles.isEmpty())
    }

    @Test
    fun noNetworkIsOfflineWithoutProbes() = runTest {
        val s = Setup(this, kind = NetworkKind.NONE)
        s.net.setConfig(conf)
        assertEquals(Route.OFFLINE, s.net.evaluate("test"))
        assertTrue(s.probes.isEmpty())
    }

    @Test
    fun tunnelProbeFailingTwiceIsOfflineAndClosesTunnel() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE, tunnel = ProbeResult.UNREACHABLE)
        s.net.setConfig(conf)
        assertEquals(Route.OFFLINE, s.net.evaluate("test"))
        assertEquals(listOf("direct", "tunnel", "tunnel"), s.probes)
        assertEquals(0, s.engine.open)
        assertFalse(s.net.status.value.tunnelUp)
    }

    @Test
    fun endpointNotResolvableIsOffline() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE, endpointOk = false)
        s.net.setConfig(conf)
        assertEquals(Route.OFFLINE, s.net.evaluate("test"))
        assertTrue(s.net.status.value.detail!!.contains("can't be resolved"))
    }

    @Test
    fun engineFailureIsOffline() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE)
        s.engine.fail = true
        s.net.setConfig(conf)
        assertEquals(Route.OFFLINE, s.net.evaluate("test"))
    }

    @Test
    fun modesOffAndAlways() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE)
        s.net.setConfig(conf)
        s.net.setMode(TunnelMode.OFF)
        assertEquals(Route.OFFLINE, s.net.evaluate("test"))
        assertTrue(s.engine.handles.isEmpty())
        s.direct = ProbeResult.OK
        s.net.setMode(TunnelMode.ALWAYS)
        assertEquals(Route.TUNNEL, s.net.evaluate("test"))
        assertFalse("direct probe skipped", s.probes.last() == "direct")
    }

    @Test
    fun routerSendsOnlyHomeAddressesThroughTunnel() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE)
        s.net.setConfig(conf)
        s.net.evaluate("test")
        val r = s.net.router
        assertNotNull(r.proxyFor(InetAddress.getByName("192.168.43.72")))
        assertNotNull(r.proxyFor(InetAddress.getByName("192.168.43.10"))) // AllowedIPs home net
        assertNull(r.proxyFor(InetAddress.getByName("93.184.216.34"))) // internet (0.0.0.0/0 ignored)
        assertEquals(listOf(InetAddress.getByName("192.168.43.72")), r.lookup("server.fritz.box"))
        assertNull(r.lookup("example.org"))
    }

    @Test
    fun routerIsDirectAtHome() = runTest {
        val s = Setup(this)
        s.net.setConfig(conf)
        s.net.evaluate("test")
        assertNull(s.net.router.proxyFor(InetAddress.getByName("192.168.43.72")))
        assertNull(s.net.router.lookup("server.fritz.box"))
    }

    @Test
    fun stalledTunnelIsRecheckedAndGoesOffline() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE)
        s.net.setConfig(conf)
        s.net.start()
        runCurrent()
        advanceTimeBy(100)
        assertEquals(Route.TUNNEL, s.net.status.value.route)
        val h = s.engine.handles.single()
        // healthy: answers come back
        repeat(6) { h.tx += 500; h.rx += 800; advanceTimeBy(5_000) }
        // idle, nothing sent: no stall however long
        advanceTimeBy(60_000)
        // a slow answer (15 s) is no stall
        h.tx += 300; advanceTimeBy(15_000); h.rx += 2_000; advanceTimeBy(10_000)
        assertEquals(Route.TUNNEL, s.net.status.value.route)
        assertEquals(listOf("direct", "tunnel"), s.probes)
        // the peer is gone: a request goes in, nothing comes back, the tunnel probe fails
        s.tunnel = ProbeResult.UNREACHABLE
        h.tx += 148
        advanceTimeBy(26_000)
        assertEquals(Route.OFFLINE, s.net.status.value.route)
        assertTrue(h.closed)
        s.net.stop()
    }

    @Test
    fun idleTunnelGoesDownAndComesBackOnDemand() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE)
        s.net.setConfig(conf)
        s.net.idleMinutes = 5
        s.net.start()
        runCurrent()
        advanceTimeBy(100)
        assertEquals(Route.TUNNEL, s.net.status.value.route)
        val h = s.engine.handles.single()
        h.idle = 6 * 60_000L
        advanceTimeBy(31_000)
        assertTrue(h.closed)
        assertEquals(Route.TUNNEL, s.net.status.value.route)
        assertFalse(s.net.status.value.tunnelUp)
        // The next request wakes it up.
        assertNotNull(s.net.router.proxyFor(InetAddress.getByName("192.168.43.72")))
        assertEquals(2, s.engine.handles.size)
        s.net.stop()
    }

    @Test
    fun networkChangeTriggersRecheckAndRebind() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE, kind = NetworkKind.CELLULAR)
        s.net.setConfig(conf)
        s.net.start()
        advanceTimeBy(100)
        assertEquals(Route.TUNNEL, s.net.status.value.route)
        val h = s.engine.handles.last()
        // Home Wi-Fi: the server answers directly, the tunnel goes down.
        s.direct = ProbeResult.OK
        s.network.value = NetworkState(NetworkKind.WIFI, 2)
        advanceTimeBy(100)
        assertEquals(Route.DIRECT, s.net.status.value.route)
        assertTrue(h.rebinds >= 1)
        assertEquals(0, s.engine.open)
        s.net.stop()
    }

    @Test
    fun offlineRetriesLater() = runTest {
        val s = Setup(this, direct = ProbeResult.UNREACHABLE)
        s.net.start()
        advanceTimeBy(100)
        assertEquals(Route.OFFLINE, s.net.status.value.route)
        s.direct = ProbeResult.OK
        advanceTimeBy(16_000)
        assertEquals(Route.DIRECT, s.net.status.value.route)
        s.net.stop()
    }

    @Test
    fun failedConnectionTriggersRecheck() = runTest {
        val s = Setup(this)
        s.net.setConfig(conf)
        s.net.start()
        advanceTimeBy(100)
        assertEquals(Route.DIRECT, s.net.status.value.route)
        s.direct = ProbeResult.UNREACHABLE
        s.net.router.connectFailed(InetAddress.getByName("192.168.43.72"))
        advanceTimeBy(100)
        assertEquals(Route.TUNNEL, s.net.status.value.route)
        // Failures elsewhere do not matter.
        val n = s.probes.size
        s.net.router.connectFailed(InetAddress.getByName("93.184.216.34"))
        advanceUntilIdleSafe()
        assertEquals(n, s.probes.size)
        s.net.stop()
    }

    private fun TestScope.advanceUntilIdleSafe() = advanceTimeBy(1_000)
}
