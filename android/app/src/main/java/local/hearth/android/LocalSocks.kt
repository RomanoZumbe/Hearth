package local.hearth.android

import java.io.BufferedInputStream
import java.io.Closeable
import java.io.DataInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import kotlin.concurrent.thread

/**
 * The WebView's door to the home network when the app is away (access from away): a SOCKS
 * server on 127.0.0.1 (SOCKS5, and SOCKS4/4a in case the WebView speaks that). Android's WebView
 * can't take a socket factory, but it can be given a proxy for one host (androidx.webkit
 * ProxyController); the WebView can't log in to a proxy either, so this door has no password.
 * [connect] therefore decides what may pass: the app's own server (through the tunnel or
 * directly, whatever the route is) and nothing else at home. Other apps on the phone could knock
 * too, but they only reach the Hearth server's web port, which asks for its own login.
 */
class LocalSocks(
    /** A connected socket to host:port, or null when it isn't allowed or can't be reached. */
    private val connect: (host: String, port: Int) -> Socket?,
) : Closeable {
    private val server = ServerSocket(0, 50, LOOPBACK)
    val port: Int get() = server.localPort

    @Volatile
    private var closed = false

    fun start(): LocalSocks {
        thread(name = "hearth-socks", isDaemon = true) {
            while (!closed) {
                val c = try {
                    server.accept()
                } catch (e: IOException) {
                    if (closed) break else continue
                }
                thread(name = "hearth-socks-conn", isDaemon = true) { handle(c) }
            }
        }
        return this
    }

    override fun close() {
        closed = true
        runCatching { server.close() }
    }

    private fun handle(c: Socket) {
        var remote: Socket? = null
        try {
            c.soTimeout = 15_000
            val inp = DataInputStream(BufferedInputStream(c.getInputStream()))
            val out = c.getOutputStream()
            remote = when (inp.readUnsignedByte()) {
                5 -> socks5(inp, out)
                4 -> socks4(inp, out)
                else -> null
            } ?: return
            c.soTimeout = 0
            val r = remote
            // both directions until either side closes
            val up = thread(name = "hearth-socks-up", isDaemon = true) { pipe(inp, r.getOutputStream()) { runCatching { r.shutdownOutput() } } }
            pipe(r.getInputStream(), out) { runCatching { c.shutdownOutput() } }
            up.join(60_000)
        } catch (_: IOException) {
            // the WebView or the far side went away
        } finally {
            runCatching { remote?.close() }
            runCatching { c.close() }
        }
    }

    private fun socks5(inp: DataInputStream, out: OutputStream): Socket? {
        val n = inp.readUnsignedByte()
        val methods = ByteArray(n).also { inp.readFully(it) }
        if (0.toByte() !in methods) {
            out.write(byteArrayOf(5, 0xff.toByte()))
            return null
        }
        out.write(byteArrayOf(5, 0))
        out.flush()
        val head = ByteArray(4).also { inp.readFully(it) }
        val host = when (head[3].toInt()) {
            1 -> InetAddress.getByAddress(ByteArray(4).also { inp.readFully(it) }).hostAddress
            4 -> InetAddress.getByAddress(ByteArray(16).also { inp.readFully(it) }).hostAddress
            3 -> String(ByteArray(inp.readUnsignedByte()).also { inp.readFully(it) }, Charsets.US_ASCII)
            else -> null
        }
        val port = inp.readUnsignedShort()
        val reply = { code: Int -> out.write(byteArrayOf(5, code.toByte(), 0, 1, 0, 0, 0, 0, 0, 0)); out.flush() }
        if (head[1].toInt() != 1 || host == null) {
            reply(7) // only CONNECT
            return null
        }
        val s = runCatching { connect(host, port) }.getOrNull()
        reply(if (s == null) 2 else 0)
        return s
    }

    private fun socks4(inp: DataInputStream, out: OutputStream): Socket? {
        val cmd = inp.readUnsignedByte()
        val port = inp.readUnsignedShort()
        val ip = ByteArray(4).also { inp.readFully(it) }
        readZ(inp) // user id
        // SOCKS4a: 0.0.0.x and the name after the user id
        val host = if (ip[0].toInt() == 0 && ip[1].toInt() == 0 && ip[2].toInt() == 0 && ip[3].toInt() != 0) readZ(inp) else InetAddress.getByAddress(ip).hostAddress
        val s = if (cmd == 1) runCatching { connect(host ?: "", port) }.getOrNull() else null
        out.write(byteArrayOf(0, if (s == null) 0x5b else 0x5a, 0, 0, 0, 0, 0, 0))
        out.flush()
        return s
    }

    private fun readZ(inp: InputStream): String {
        val b = StringBuilder()
        while (b.length < 256) {
            val c = inp.read()
            if (c <= 0) break
            b.append(c.toChar())
        }
        return b.toString()
    }

    private fun pipe(from: InputStream, to: OutputStream, done: () -> Unit) {
        val buf = ByteArray(32 * 1024)
        try {
            while (true) {
                val n = from.read(buf)
                if (n < 0) break
                to.write(buf, 0, n)
                to.flush()
            }
        } catch (_: IOException) {
        } finally {
            done()
        }
    }

    companion object {
        private val LOOPBACK: InetAddress = InetAddress.getByAddress("localhost", byteArrayOf(127, 0, 0, 1))
    }
}
