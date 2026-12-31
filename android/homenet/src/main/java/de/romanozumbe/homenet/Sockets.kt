package de.romanozumbe.homenet

import okhttp3.Dns
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketAddress
import java.net.UnknownHostException
import javax.net.SocketFactory

/** The SOCKS5 door of a running tunnel. */
class ProxyTarget(val port: Int, val user: String, val password: String) {
    override fun toString() = "ProxyTarget(127.0.0.1:$port, credentials=<redacted>)"
}

/** What the network layer asks the reachability logic ([HomeNet] or a fixed route for probes). */
interface HomeRouter {
    /**
     * The proxy for a connection to [address], or null for a direct connection. May block a
     * moment: while the route is being decided, or while an idle tunnel comes back up.
     */
    fun proxyFor(address: InetAddress): ProxyTarget?

    /** Addresses for [host] through the tunnel's DNS, or null to use the system resolver. */
    fun lookup(host: String): List<InetAddress>?

    /** A connection to [address] failed (direct or through the tunnel): re-check the route. */
    fun connectFailed(address: InetAddress) {}

    /** [socket] is connected to [address], through the tunnel ([proxied]) or directly. */
    fun connected(address: InetAddress, socket: Socket, proxied: Boolean) {}
}

/** OkHttp [Dns]: home names through the tunnel when it is in use, everything else as usual. */
class HomeNetDns(private val router: HomeRouter, private val system: Dns = Dns.SYSTEM) : Dns {
    override fun lookup(hostname: String): List<InetAddress> {
        parseIp(hostname)?.let { return listOf(it) }
        val viaTunnel = router.lookup(hostname)
        if (viaTunnel != null) {
            if (viaTunnel.isEmpty()) throw UnknownHostException(tx("$hostname (über WireGuard nicht gefunden)", "$hostname (not found through WireGuard)"))
            return viaTunnel
        }
        return system.lookup(hostname)
    }
}

/**
 * Sockets that decide at connect time: direct, or through the tunnel's SOCKS5 proxy on
 * 127.0.0.1 (username/password, random per tunnel). OkHttp creates unconnected sockets and calls
 * `connect(InetSocketAddress(ip, port), timeout)`; TLS is layered on top by OkHttp as usual.
 */
class HomeNetSocketFactory(private val router: HomeRouter) : SocketFactory() {
    override fun createSocket(): Socket = RoutedSocket(router)

    override fun createSocket(host: String, port: Int): Socket = createSocket().also { it.connect(InetSocketAddress(host, port)) }

    override fun createSocket(host: String, port: Int, localHost: InetAddress?, localPort: Int): Socket =
        createSocket(host, port)

    override fun createSocket(host: InetAddress, port: Int): Socket = createSocket().also { it.connect(InetSocketAddress(host, port)) }

    override fun createSocket(address: InetAddress, port: Int, localAddress: InetAddress?, localPort: Int): Socket =
        createSocket(address, port)
}

private val LOOPBACK: InetAddress = InetAddress.getByAddress("localhost", byteArrayOf(127, 0, 0, 1))

internal class RoutedSocket(private val router: HomeRouter) : Socket() {
    /** The address the app asked for (not 127.0.0.1 when proxied), for OkHttp's route logging. */
    private var target: InetSocketAddress? = null

    override fun connect(endpoint: SocketAddress?, timeout: Int) {
        val ep = endpoint as? InetSocketAddress ?: throw IOException("unsupported address")
        target = ep
        val ip = ep.address
        val proxy = if (ip == null) null else router.proxyFor(ip)
        try {
            if (proxy == null) {
                super.connect(ep, timeout)
            } else {
                // 127.0.0.1 explicitly: Android's getLoopbackAddress() is ::1, the proxy listens on IPv4.
                super.connect(InetSocketAddress(LOOPBACK, proxy.port), timeout)
                Socks5.connect(this, proxy, ep, timeout)
            }
            if (ip != null) router.connected(ip, this, proxy != null)
        } catch (e: IOException) {
            if (ip != null) router.connectFailed(ip)
            runCatching { close() }
            throw e
        }
    }

    override fun getInetAddress(): InetAddress? = target?.address ?: super.getInetAddress()

    override fun getPort(): Int = target?.port ?: super.getPort()

    override fun getRemoteSocketAddress(): SocketAddress? = target ?: super.getRemoteSocketAddress()
}

/** Client side of SOCKS5 CONNECT with username/password (RFC 1928/1929). */
internal object Socks5 {
    fun connect(s: Socket, proxy: ProxyTarget, target: InetSocketAddress, timeoutMs: Int) {
        val oldTimeout = s.soTimeout
        s.soTimeout = if (timeoutMs > 0) timeoutMs else 10_000
        val out = s.getOutputStream()
        val inp = s.getInputStream()
        fun read(n: Int): ByteArray {
            val b = ByteArray(n)
            var off = 0
            while (off < n) {
                val r = inp.read(b, off, n - off)
                if (r < 0) throw IOException(tx("WireGuard-Proxy hat die Verbindung geschlossen", "WireGuard proxy closed the connection"))
                off += r
            }
            return b
        }
        out.write(byteArrayOf(5, 1, 2))
        out.flush()
        val m = read(2)
        if (m[0].toInt() != 5 || m[1].toInt() != 2) throw IOException(tx("WireGuard-Proxy: unerwartete Antwort", "WireGuard proxy: unexpected answer"))
        val u = proxy.user.toByteArray()
        val p = proxy.password.toByteArray()
        out.write(byteArrayOf(1, u.size.toByte()) + u + byteArrayOf(p.size.toByte()) + p)
        out.flush()
        if (read(2)[1].toInt() != 0) throw IOException(tx("WireGuard-Proxy: Anmeldung abgelehnt", "WireGuard proxy: login refused"))
        val addr = target.address
        val req = if (addr != null) {
            val raw = addr.address
            byteArrayOf(5, 1, 0, if (raw.size == 4) 1 else 4) + raw
        } else {
            val name = target.hostString.toByteArray()
            byteArrayOf(5, 1, 0, 3, name.size.toByte()) + name
        }
        out.write(req + byteArrayOf((target.port shr 8).toByte(), target.port.toByte()))
        out.flush()
        val head = read(4)
        if (head[1].toInt() != 0) throw java.net.ConnectException(tx("Über WireGuard nicht erreichbar (${head[1]})", "Not reachable through WireGuard (${head[1]})"))
        when (head[3].toInt()) {
            1 -> read(4 + 2)
            4 -> read(16 + 2)
            3 -> read((read(1)[0].toInt() and 0xff) + 2)
            else -> throw IOException(tx("WireGuard-Proxy: unerwartete Antwort", "WireGuard proxy: unexpected answer"))
        }
        s.soTimeout = oldTimeout
    }
}
