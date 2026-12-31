package de.romanozumbe.homenet

import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.Base64

/** A parse error with a message for the import dialog. Never contains key material. */
class WgConfigException(message: String) : Exception(message)

/** An IP prefix (`192.168.43.0/24`). */
data class Cidr(val address: InetAddress, val bits: Int) {
    private val bytes = address.address

    fun contains(ip: InetAddress): Boolean {
        val other = ip.address
        if (other.size != bytes.size) return false
        var left = bits
        for (i in bytes.indices) {
            if (left <= 0) return true
            val mask = if (left >= 8) 0xff else (0xff shl (8 - left)) and 0xff
            if ((bytes[i].toInt() and mask) != (other[i].toInt() and mask)) return false
            left -= 8
        }
        return true
    }

    /** `0.0.0.0/0` or `::/0`: "everything", not a home route. */
    val isDefault: Boolean get() = bits == 0

    override fun toString() = "${address.hostAddress}/$bits"

    companion object {
        fun parse(text: String): Cidr {
            val t = text.trim()
            val slash = t.indexOf('/')
            val ip = parseIp(if (slash < 0) t else t.substring(0, slash)) ?: throw WgConfigException(tx("Ungültige IP-Adresse: $t", "Not an IP address: $t"))
            val max = ip.address.size * 8
            val bits = if (slash < 0) max else t.substring(slash + 1).toIntOrNull() ?: -1
            if (bits !in 0..max) throw WgConfigException(tx("Ungültiges Netz: $t", "Not a network: $t"))
            return Cidr(ip, bits)
        }
    }
}

/** An IPv4/IPv6 literal without any DNS lookup, or null. */
fun parseIp(text: String): InetAddress? {
    val t = text.trim().removePrefix("[").removeSuffix("]")
    if (t.isEmpty()) return null
    val v4 = Regex("""\d{1,3}(\.\d{1,3}){3}""")
    return when {
        v4.matches(t) -> if (t.split('.').all { it.toInt() <= 255 }) InetAddress.getByName(t) else null
        t.contains(':') && t.all { it.isDigit() || it in 'a'..'f' || it in 'A'..'F' || it == ':' || it == '.' } ->
            runCatching { InetAddress.getByName(t) }.getOrNull()
        else -> null
    }
}

/**
 * A wg-quick configuration as FRITZ!OS exports it for "einzelnes Gerät" (QR code or .conf):
 * one `[Interface]` and one `[Peer]`. Keys stay in memory only as long as needed and are never
 * printed: [toString] is redacted.
 */
class WgConfig(
    val privateKey: ByteArray,
    val addresses: List<Cidr>,
    /** DNS servers (IPs) from the `DNS` line. */
    val dns: List<InetAddress>,
    /** Search domains from the `DNS` line (non-IP entries, e.g. `fritz.box`). */
    val searchDomains: List<String>,
    val mtu: Int?,
    val peerPublicKey: ByteArray,
    val presharedKey: ByteArray?,
    val allowedIps: List<Cidr>,
    /** `host:port` as written (a MyFRITZ name or an IP). */
    val endpointHost: String,
    val endpointPort: Int,
    val keepalive: Int?,
    /** Names and addresses behind the tunnel, from `#homenet-host = name ip[,ip]` lines (other WireGuard apps skip them). */
    val hosts: Map<String, List<InetAddress>> = emptyMap(),
) {
    /** The networks reached through the tunnel (AllowedIPs without the default routes). */
    val homeRoutes: List<Cidr> get() = allowedIps.filterNot { it.isDefault }

    /** Short, secret-free description for the settings screen. */
    val summary: String get() = "$endpointHost:$endpointPort · ${addresses.joinToString { it.address.hostAddress ?: "" }}"

    /**
     * The UAPI text for wireguard-go (keys in hex). [endpoint] is the resolved endpoint: Go's
     * resolver does not work on Android, so the app resolves the name.
     */
    fun toUapi(endpoint: InetSocketAddress): String = buildString {
        append("private_key=").append(hex(privateKey)).append('\n')
        append("replace_peers=true\n")
        append("public_key=").append(hex(peerPublicKey)).append('\n')
        presharedKey?.let { append("preshared_key=").append(hex(it)).append('\n') }
        append("endpoint=").append(endpointText(endpoint)).append('\n')
        keepalive?.let { append("persistent_keepalive_interval=").append(it).append('\n') }
        append("replace_allowed_ips=true\n")
        for (c in allowedIps) append("allowed_ip=").append(c).append('\n')
    }

    fun peerPublicKeyHex(): String = hex(peerPublicKey)

    override fun toString() = "WgConfig($summary, allowed=${allowedIps.joinToString()}, keys=<redacted>)"

    companion object {
        private val HOST_LINE = Regex("""#homenet-host\s*=\s*(\S+)\s+(\S+)""")

        /** Parses a wg-quick file (also as pasted text or QR content). */
        fun parse(text: String): WgConfig {
            var section = ""
            val iface = HashMap<String, MutableList<String>>()
            val peer = HashMap<String, MutableList<String>>()
            var peers = 0
            val hosts = HashMap<String, List<InetAddress>>()
            for (raw in text.lineSequence()) {
                HOST_LINE.matchEntire(raw.trim())?.let { m ->
                    hosts[m.groupValues[1].lowercase().trimEnd('.')] = m.groupValues[2].split(',').map { Cidr.parse(it).address }
                }
                val line = raw.substringBefore('#').trim()
                if (line.isEmpty()) continue
                if (line.startsWith("[")) {
                    section = line.lowercase()
                    if (section == "[peer]") peers++
                    continue
                }
                val eq = line.indexOf('=')
                if (eq < 0) throw WgConfigException(tx("Unbekannte Zeile in der Konfiguration", "Unknown line in the configuration"))
                val key = line.substring(0, eq).trim().lowercase()
                val value = line.substring(eq + 1).trim()
                val target = when (section) {
                    "[interface]" -> iface
                    "[peer]" -> peer
                    else -> throw WgConfigException(tx("Keine WireGuard-Konfiguration ([Interface] fehlt)", "Not a WireGuard configuration ([Interface] is missing)"))
                }
                target.getOrPut(key) { ArrayList() }.add(value)
            }
            if (iface.isEmpty()) throw WgConfigException(tx("Keine WireGuard-Konfiguration ([Interface] fehlt)", "Not a WireGuard configuration ([Interface] is missing)"))
            if (peers != 1) throw WgConfigException(if (peers == 0) tx("[Peer] fehlt", "[Peer] is missing") else tx("Nur eine Gegenstelle ([Peer]) wird unterstützt", "Only one [Peer] is supported"))

            fun list(map: Map<String, List<String>>, key: String) =
                map[key].orEmpty().flatMap { it.split(',') }.map { it.trim() }.filter { it.isNotEmpty() }

            val privateKey = key(iface["privatekey"]?.singleOrNull(), "PrivateKey")
            val addresses = list(iface, "address").map(Cidr::parse)
            if (addresses.isEmpty()) throw WgConfigException(tx("Address fehlt", "Address is missing"))
            val dnsEntries = list(iface, "dns")
            val dns = dnsEntries.mapNotNull(::parseIp)
            val search = dnsEntries.filter { parseIp(it) == null }.map { it.lowercase().trimEnd('.') }
            val mtu = iface["mtu"]?.singleOrNull()?.let { it.toIntOrNull() ?: throw WgConfigException(tx("Ungültige MTU", "Not a valid MTU")) }

            val pub = key(peer["publickey"]?.singleOrNull(), "PublicKey")
            val psk = peer["presharedkey"]?.singleOrNull()?.let { key(it, "PresharedKey") }
            val allowed = list(peer, "allowedips").map(Cidr::parse)
            if (allowed.isEmpty()) throw WgConfigException(tx("AllowedIPs fehlt", "AllowedIPs is missing"))
            val endpoint = peer["endpoint"]?.singleOrNull() ?: throw WgConfigException(tx("Endpoint fehlt", "Endpoint is missing"))
            val (host, port) = splitEndpoint(endpoint)
            val keepalive = peer["persistentkeepalive"]?.singleOrNull()?.let {
                it.toIntOrNull()?.takeIf { k -> k in 0..65535 } ?: throw WgConfigException(tx("Ungültiges PersistentKeepalive", "Not a valid PersistentKeepalive"))
            }
            return WgConfig(privateKey, addresses, dns, search, mtu, pub, psk, allowed, host, port, keepalive?.takeIf { it > 0 }, hosts)
        }

        private fun key(value: String?, name: String): ByteArray {
            if (value == null) throw WgConfigException(tx("$name fehlt", "$name is missing"))
            val bytes = try {
                Base64.getDecoder().decode(value)
            } catch (e: IllegalArgumentException) {
                throw WgConfigException(tx("$name ist kein gültiger Schlüssel", "$name is not a valid key"))
            }
            if (bytes.size != 32) throw WgConfigException(tx("$name ist kein gültiger Schlüssel", "$name is not a valid key"))
            return bytes
        }

        private fun splitEndpoint(text: String): Pair<String, Int> {
            val t = text.trim()
            val host: String
            val portText: String
            if (t.startsWith("[")) {
                val end = t.indexOf("]:")
                if (end < 0) throw WgConfigException(tx("Ungültiger Endpoint", "Not a valid Endpoint"))
                host = t.substring(1, end)
                portText = t.substring(end + 2)
            } else {
                val colon = t.lastIndexOf(':')
                if (colon <= 0) throw WgConfigException(tx("Endpoint ohne Port", "Endpoint without a port"))
                host = t.substring(0, colon)
                portText = t.substring(colon + 1)
            }
            val port = portText.toIntOrNull()?.takeIf { it in 1..65535 } ?: throw WgConfigException(tx("Ungültiger Port im Endpoint", "Not a valid port in Endpoint"))
            if (host.isBlank()) throw WgConfigException(tx("Ungültiger Endpoint", "Not a valid Endpoint"))
            return host to port
        }

        internal fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

        fun endpointText(a: InetSocketAddress): String {
            val ip = a.address?.hostAddress ?: a.hostString
            return if (ip.contains(':')) "[$ip]:${a.port}" else "$ip:${a.port}"
        }
    }
}
