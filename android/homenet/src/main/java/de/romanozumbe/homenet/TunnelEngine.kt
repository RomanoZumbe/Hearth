package de.romanozumbe.homenet

import android.util.Log
import de.romanozumbe.homenet.wgnet.Logger
import de.romanozumbe.homenet.wgnet.Tunnel
import de.romanozumbe.homenet.wgnet.Wgnet
import java.net.InetAddress
import java.net.InetSocketAddress

/** A running tunnel: the SOCKS5 door on 127.0.0.1 plus DNS through the tunnel. */
interface TunnelHandle {
    val proxyPort: Int
    val proxyUser: String
    val proxyPassword: String

    /** Looks [host] up through the tunnel's DNS servers. */
    fun resolve(host: String, timeoutMs: Int): List<InetAddress>

    fun setEndpoint(endpoint: InetSocketAddress)

    /** The phone's default network changed: new UDP socket. */
    fun rebind()

    /** Seconds since epoch of the newest handshake, 0 = none. */
    fun lastHandshake(): Long
    fun rxBytes(): Long
    fun txBytes(): Long
    fun idleMillis(): Long
    fun close()
}

/** Starts tunnels; [GoTunnelEngine] in the app, fakes in tests. */
fun interface TunnelEngine {
    /** @throws java.io.IOException when the tunnel cannot start. */
    fun start(config: WgConfig, endpoint: InetSocketAddress, dns: List<InetAddress>): TunnelHandle
}

/** A new WireGuard key pair in base64: private key, public key. */
fun newKeyPair(): Pair<String, String> = Wgnet.newKeyPair().split(' ').let { it[0] to it[1] }

/** wireguard-go + gVisor netstack through gomobile (go/, `libgojni.so`). */
object GoTunnelEngine : TunnelEngine {
    private const val TAG = "HomeNet"

    init {
        Wgnet.setLogger(object : Logger {
            override fun log(line: String) {
                Log.i(TAG, line)
            }
        })
    }

    override fun start(config: WgConfig, endpoint: InetSocketAddress, dns: List<InetAddress>): TunnelHandle {
        val addrs = config.addresses.joinToString(",") { it.address.hostAddress ?: "" }
        val dnsText = dns.joinToString(",") { it.hostAddress ?: "" }
        val t = try {
            Wgnet.start(config.toUapi(endpoint), addrs, dnsText, (config.mtu ?: 1280).toLong())
        } catch (e: Exception) {
            throw java.io.IOException(e.message ?: tx("WireGuard konnte nicht starten", "WireGuard could not start"))
        }
        return GoHandle(t, config.peerPublicKeyHex())
    }

    private class GoHandle(private val t: Tunnel, private val peerKey: String) : TunnelHandle {
        override val proxyPort = t.proxyPort().toInt()
        override val proxyUser: String = t.proxyUser()
        override val proxyPassword: String = t.proxyPassword()

        override fun resolve(host: String, timeoutMs: Int): List<InetAddress> = try {
            t.resolve(host, timeoutMs.toLong()).split(',').mapNotNull { parseIp(it) }
        } catch (e: Exception) {
            emptyList()
        }

        override fun setEndpoint(endpoint: InetSocketAddress) {
            runCatching { t.setEndpoint(peerKey, WgConfig.endpointText(endpoint)) }
        }

        override fun rebind() {
            runCatching { t.rebind() }
        }

        override fun lastHandshake() = t.lastHandshakeUnix()
        override fun rxBytes() = t.rxBytes()
        override fun txBytes() = t.txBytes()
        override fun idleMillis() = t.idleMillis()
        override fun close() = t.close()
    }
}
