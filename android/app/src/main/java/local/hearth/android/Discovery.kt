package local.hearth.android

import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.SocketTimeoutException

/** A Hearth server found on the local network. */
data class FoundServer(val name: String, val url: String, val endpointPort: Int = 9331)

/**
 * Finds Hearth servers by UDP broadcast ("HEARTH-DISCOVER 2" to port 9332); servers answer with
 * JSON that includes their web port. Blocking: call from a background thread.
 */
object Discovery {
    private const val PORT = 9332
    private val QUERY = "HEARTH-DISCOVER 2".toByteArray()

    fun search(timeoutMs: Int = 1500): List<FoundServer> {
        val found = LinkedHashMap<String, FoundServer>()
        DatagramSocket().use { sock ->
            sock.broadcast = true
            sock.soTimeout = 300
            val targets = listOf(InetAddress.getByName("255.255.255.255"))
            repeat(2) { for (t in targets) runCatching { sock.send(DatagramPacket(QUERY, QUERY.size, t, PORT)) } }
            val buf = ByteArray(1024)
            val end = System.currentTimeMillis() + timeoutMs
            while (System.currentTimeMillis() < end) {
                val p = DatagramPacket(buf, buf.size)
                try {
                    sock.receive(p)
                } catch (_: SocketTimeoutException) {
                    continue
                }
                val text = String(p.data, 0, p.length)
                val json = runCatching { JSONObject(text) }.getOrNull() ?: continue
                val port = json.optInt("http_port", 0)
                if (port <= 0) continue
                val host = p.address.hostAddress ?: continue
                val url = if (host.contains(':')) "http://[$host]:$port" else "http://$host:$port"
                found[url] = FoundServer(json.optString("name", "Hearth"), url, json.optInt("endpoint_port", 9331))
            }
        }
        return found.values.toList()
    }
}
