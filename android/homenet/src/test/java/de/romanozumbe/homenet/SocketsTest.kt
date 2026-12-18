package de.romanozumbe.homenet

import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.DataInputStream
import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/**
 * The SOCKS5 client against a small SOCKS5 server in the test (the Go side is tested in go/):
 * a request "through the tunnel" reaches MockWebServer via the proxy, others go direct.
 */
class SocketsTest {
    private lateinit var web: MockWebServer
    private lateinit var proxy: ServerSocket
    private val proxied = AtomicInteger()
    private val user = "u1"
    private val pass = "secret-password"

    @Before
    fun setUp() {
        web = MockWebServer()
        web.start()
        proxy = ServerSocket(0, 50, InetAddress.getLoopbackAddress())
        thread(isDaemon = true) {
            while (!proxy.isClosed) {
                val c = runCatching { proxy.accept() }.getOrNull() ?: break
                thread(isDaemon = true) { serveSocks(c) }
            }
        }
    }

    @After
    fun tearDown() {
        proxy.close()
        web.close()
    }

    private fun serveSocks(c: Socket) {
        c.use {
            val inp = DataInputStream(c.getInputStream())
            val out = c.getOutputStream()
            check(inp.readByte().toInt() == 5)
            val n = inp.readByte().toInt()
            inp.readFully(ByteArray(n))
            out.write(byteArrayOf(5, 2))
            check(inp.readByte().toInt() == 1)
            val u = ByteArray(inp.readByte().toInt()).also(inp::readFully)
            val p = ByteArray(inp.readByte().toInt()).also(inp::readFully)
            if (String(u) != user || String(p) != pass) {
                out.write(byteArrayOf(1, 1))
                return
            }
            out.write(byteArrayOf(1, 0))
            val head = ByteArray(4).also(inp::readFully)
            val ip = InetAddress.getByAddress(ByteArray(if (head[3].toInt() == 1) 4 else 16).also(inp::readFully))
            val port = inp.readUnsignedShort()
            val up = Socket(ip, port)
            out.write(byteArrayOf(5, 0, 0, 1, 0, 0, 0, 0, 0, 0))
            proxied.incrementAndGet()
            val t = thread { runCatching { up.getInputStream().copyTo(out) } }
            runCatching { c.getInputStream().copyTo(up.getOutputStream()) }
            t.join(2000)
            up.close()
        }
    }

    private fun router(viaProxy: Boolean, password: String = pass) = object : HomeRouter {
        override fun proxyFor(address: InetAddress) = if (viaProxy) ProxyTarget(proxy.localPort, user, password) else null
        override fun lookup(host: String): List<InetAddress>? = if (host == "server.fritz.box") listOf(InetAddress.getLoopbackAddress()) else null
    }

    private fun client(r: HomeRouter) = OkHttpClient.Builder().socketFactory(HomeNetSocketFactory(r)).dns(HomeNetDns(r)).build()

    @Test
    fun throughProxy() {
        web.enqueue(MockResponse().setBody("hallo"))
        val r = client(router(true)).newCall(Request.Builder().url(web.url("/api/v1/info")).build()).execute()
        assertEquals("hallo", r.body!!.string())
        assertEquals(1, proxied.get())
    }

    @Test
    fun directWhenRouterSaysSo() {
        web.enqueue(MockResponse().setBody("direkt"))
        val r = client(router(false)).newCall(Request.Builder().url(web.url("/")).build()).execute()
        assertEquals("direkt", r.body!!.string())
        assertEquals(0, proxied.get())
    }

    @Test
    fun homeNameResolvedByRouter() {
        web.enqueue(MockResponse().setBody("name"))
        val url = web.url("/").newBuilder().host("server.fritz.box").build()
        val r = client(router(true)).newCall(Request.Builder().url(url).build()).execute()
        assertEquals("name", r.body!!.string())
    }

    @Test
    fun wrongPasswordFailsAndReports() {
        val failed = AtomicInteger()
        val r = object : HomeRouter by router(true, "wrong") {
            override fun connectFailed(address: InetAddress) {
                failed.incrementAndGet()
            }
        }
        assertThrows(IOException::class.java) {
            client(r).newBuilder().retryOnConnectionFailure(false).build()
                .newCall(Request.Builder().url(web.url("/")).build()).execute()
        }
        assertTrue(failed.get() >= 1)
    }

    @Test
    fun dnsFallsBackToSystemAndIpLiteralsStayLiterals() {
        val dns = HomeNetDns(router(true))
        assertEquals(listOf(InetAddress.getByName("192.168.43.72")), dns.lookup("192.168.43.72"))
        assertEquals(InetAddress.getLoopbackAddress(), dns.lookup("server.fritz.box").single())
        assertNull(router(true).lookup("example.org"))
    }
}
