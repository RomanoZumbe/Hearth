package local.hearth.android

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import java.io.DataInputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

/** The WebView's SOCKS door: SOCKS5 (name and IPv4), SOCKS4a, and refusing what isn't allowed. */
class LocalSocksTest {
    private lateinit var echo: ServerSocket
    private lateinit var door: LocalSocks
    private val asked = CopyOnWriteArrayList<String>()
    private val loop = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))

    @Before
    fun setUp() {
        echo = ServerSocket(0, 50, loop)
        thread(isDaemon = true) {
            while (!echo.isClosed) {
                val c = runCatching { echo.accept() }.getOrNull() ?: break
                thread(isDaemon = true) { c.use { runCatching { c.getInputStream().copyTo(c.getOutputStream()) } } }
            }
        }
        // only "hearth.test" and 127.0.0.1 on the echo port; the name stands for the server
        door = LocalSocks { host, port ->
            asked += "$host:$port"
            if (port == echo.localPort && (host == "hearth.test" || host == "127.0.0.1")) Socket().apply { connect(InetSocketAddress(loop, port), 2000) } else null
        }.start()
    }

    @After
    fun tearDown() {
        door.close()
        echo.close()
    }

    private fun roundTrip(s: Socket) {
        s.getOutputStream().write("ping".toByteArray())
        val back = ByteArray(4)
        DataInputStream(s.getInputStream()).readFully(back)
        assertEquals("ping", String(back))
    }

    private fun open() = Socket(loop, door.port).apply { soTimeout = 5000 }

    private fun socks5(s: Socket, req: ByteArray): Int {
        val out = s.getOutputStream()
        val inp = DataInputStream(s.getInputStream())
        out.write(byteArrayOf(5, 1, 0))
        val m = ByteArray(2).also(inp::readFully)
        assertArrayEquals(byteArrayOf(5, 0), m)
        out.write(req)
        val reply = ByteArray(10).also(inp::readFully)
        return reply[1].toInt()
    }

    private fun port() = byteArrayOf((echo.localPort shr 8).toByte(), echo.localPort.toByte())

    @Test
    fun socks5ByName() {
        open().use { s ->
            val name = "hearth.test".toByteArray()
            assertEquals(0, socks5(s, byteArrayOf(5, 1, 0, 3, name.size.toByte()) + name + port()))
            roundTrip(s)
        }
        assertEquals("hearth.test:${echo.localPort}", asked.single())
    }

    @Test
    fun socks5ByIp() {
        open().use { s ->
            assertEquals(0, socks5(s, byteArrayOf(5, 1, 0, 1, 127, 0, 0, 1) + port()))
            roundTrip(s)
        }
    }

    @Test
    fun socks5Refused() {
        open().use { s ->
            assertEquals("not allowed", 2, socks5(s, byteArrayOf(5, 1, 0, 1, 192.toByte(), 168.toByte(), 178.toByte(), 1, 0, 22)))
        }
    }

    @Test
    fun socks5OnlyConnect() {
        open().use { s ->
            assertEquals("BIND is not supported", 7, socks5(s, byteArrayOf(5, 2, 0, 1, 127, 0, 0, 1) + port()))
        }
    }

    @Test
    fun socks4aByName() {
        open().use { s ->
            s.getOutputStream().write(byteArrayOf(4, 1) + port() + byteArrayOf(0, 0, 0, 1) + "web\u0000hearth.test\u0000".toByteArray())
            val reply = ByteArray(8).also(DataInputStream(s.getInputStream())::readFully)
            assertEquals(0x5a, reply[1].toInt())
            roundTrip(s)
        }
    }

    @Test
    fun socks4Refused() {
        open().use { s ->
            s.getOutputStream().write(byteArrayOf(4, 1, 0, 80, 10, 0, 0, 1, 0))
            val reply = ByteArray(8).also(DataInputStream(s.getInputStream())::readFully)
            assertEquals(0x5b, reply[1].toInt())
        }
    }

    @Test
    fun bigTransfer() {
        open().use { s ->
            assertEquals(0, socks5(s, byteArrayOf(5, 1, 0, 1, 127, 0, 0, 1) + port()))
            val data = ByteArray(4 shl 20) { (it * 31).toByte() }
            val writer = thread { s.getOutputStream().write(data); s.shutdownOutput() }
            val back = s.getInputStream().readBytes()
            writer.join()
            assertArrayEquals(data, back)
        }
    }
}
