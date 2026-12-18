package de.romanozumbe.homenet

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.Base64
import javax.crypto.KeyGenerator

class WgConfigTest {
    private fun key(b: Int) = Base64.getEncoder().encodeToString(ByteArray(32) { b.toByte() })

    /** Shaped like a FRITZ!OS 8 "einzelnes Gerät" export (keys made up). */
    private val fritz = """
        [Interface]
        PrivateKey = ${key(1)}
        Address = 192.168.43.201/24
        DNS = 192.168.43.1
        DNS = fritz.box

        [Peer]
        PublicKey = ${key(2)}
        PresharedKey = ${key(3)}
        AllowedIPs = 192.168.43.0/24,0.0.0.0/0
        Endpoint = abcdef123456.myfritz.net:51820
        PersistentKeepalive = 25
    """.trimIndent()

    @Test
    fun parsesFritzBoxExport() {
        val c = WgConfig.parse(fritz)
        assertEquals("abcdef123456.myfritz.net", c.endpointHost)
        assertEquals(51820, c.endpointPort)
        assertEquals(listOf(InetAddress.getByName("192.168.43.1")), c.dns)
        assertEquals(listOf("fritz.box"), c.searchDomains)
        assertEquals(listOf("192.168.43.0/24"), c.homeRoutes.map { it.toString() })
        assertEquals(25, c.keepalive)
        assertEquals("192.168.43.201", c.addresses.single().address.hostAddress)
    }

    @Test
    fun uapiHasHexKeysAndResolvedEndpoint() {
        val u = WgConfig.parse(fritz).toUapi(InetSocketAddress(InetAddress.getByName("203.0.113.7"), 51820))
        assertTrue(u.contains("private_key=" + "01".repeat(32)))
        assertTrue(u.contains("public_key=" + "02".repeat(32)))
        assertTrue(u.contains("preshared_key=" + "03".repeat(32)))
        assertTrue(u.contains("endpoint=203.0.113.7:51820"))
        assertTrue(u.contains("allowed_ip=0.0.0.0/0"))
        assertTrue(u.contains("persistent_keepalive_interval=25"))
        val v6 = WgConfig.parse(fritz).toUapi(InetSocketAddress(InetAddress.getByName("2001:db8::1"), 51820))
        assertTrue(v6.contains("endpoint=[2001:db8:0:0:0:0:0:1]:51820"))
    }

    @Test
    fun toStringHasNoKeys() {
        val c = WgConfig.parse(fritz)
        assertFalse(c.toString().contains(key(1)))
        assertFalse(c.toString().contains("01".repeat(32)))
        assertFalse(c.summary.contains(key(1)))
    }

    @Test
    fun ipv6EndpointAndCommentsAndCase() {
        val c = WgConfig.parse(
            """
            # exported
            [interface]
            privatekey = ${key(1)}
            address = 10.0.0.2/32, fd00::2/128
            [peer]
            publickey = ${key(2)}
            allowedips = 10.0.0.0/24, fd00::/64 # home
            endpoint = [2001:db8::5]:51820
            """.trimIndent(),
        )
        assertEquals("2001:db8::5", c.endpointHost)
        assertEquals(2, c.addresses.size)
        assertNull(c.presharedKey)
        assertNull(c.keepalive)
        assertTrue(c.dns.isEmpty())
    }

    @Test
    fun rejectsBrokenInput() {
        val bad = listOf(
            "hello",
            "[Interface]\nPrivateKey = ${key(1)}\nAddress = 10.0.0.2/32\n",
            fritz.replace("PrivateKey = ${key(1)}", "PrivateKey = abc"),
            fritz.replace("Endpoint = abcdef123456.myfritz.net:51820", "Endpoint = host"),
            fritz.replace("Address = 192.168.43.201/24", "Address = 300.1.1.1/24"),
            fritz + "\n[Peer]\nPublicKey = ${key(4)}\nAllowedIPs = 10.0.0.0/8\nEndpoint = 1.2.3.4:1\n",
        )
        for (b in bad) {
            val e = assertThrows(WgConfigException::class.java) { WgConfig.parse(b) }
            assertFalse(e.message!!.contains(key(1)))
        }
    }

    @Test
    fun cidrContains() {
        val c = Cidr.parse("192.168.43.0/24")
        assertTrue(c.contains(InetAddress.getByName("192.168.43.72")))
        assertFalse(c.contains(InetAddress.getByName("192.168.44.72")))
        assertFalse(c.contains(InetAddress.getByName("::1")))
        assertTrue(Cidr.parse("10.0.0.0/7").contains(InetAddress.getByName("11.1.2.3")))
        assertTrue(Cidr.parse("0.0.0.0/0").isDefault)
        assertTrue(Cidr.parse("fd00::/64").contains(InetAddress.getByName("fd00::42")))
    }

    @Test
    fun parseIpNeverResolvesNames() {
        assertNull(parseIp("example.org"))
        assertNull(parseIp("fritz.box"))
        assertEquals(InetAddress.getByName("192.168.43.53"), parseIp("192.168.43.53"))
        assertEquals(InetAddress.getByName("::1"), parseIp("[::1]"))
    }

    @Test
    fun secretBoxRoundTrip() {
        val k = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
        val box = SecretBox { k }
        val sealed = box.seal(fritz.toByteArray())
        assertFalse(String(sealed, Charsets.ISO_8859_1).contains("PrivateKey"))
        assertEquals(fritz, String(box.open(sealed)))
        val store = HomeNetStore(kotlin.io.path.createTempDirectory().toFile(), box, null)
        assertNull(store.load())
        store.save(fritz)
        assertEquals("abcdef123456.myfritz.net", store.load()!!.endpointHost)
        assertThrows(WgConfigException::class.java) { store.save("nonsense") }
        assertEquals("abcdef123456.myfritz.net", store.load()!!.endpointHost)
        store.clear()
        assertNull(store.load())
    }
}
