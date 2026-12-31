package local.hearth.android

import de.romanozumbe.homenet.WgConfig
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Base64

class AwayAddressTest {
    private val key = Base64.getEncoder().encodeToString(ByteArray(32) { 7 })

    private fun cfg(allowed: String, dns: String = "", extra: String = "") = WgConfig.parse(
        "[Interface]\nPrivateKey = $key\nAddress = 10.77.2.10/32\n$dns\n$extra\n[Peer]\nPublicKey = $key\nAllowedIPs = $allowed\nEndpoint = vpn.example.org:47820\n",
    )

    @Test
    fun aProxyNameIsReplacedByTheHostOfTheAccess() {
        val c = cfg("192.168.1.10/32")
        assertFalse(AwayAddress.reaches("https://hearth.example.org:443", c))
        assertEquals("http://192.168.1.10:9330", AwayAddress.better("https://hearth.example.org:443", c, 0))
        assertEquals("http://192.168.1.10:8000", AwayAddress.better("https://hearth.example.org:443", c, 8000))
        assertEquals("an IP outside the access", "http://192.168.1.10:9330", AwayAddress.better("http://192.168.1.11:9330", c, 9330))
    }

    @Test
    fun anAddressThatWorksStays() {
        assertNull(AwayAddress.better("http://192.168.1.10:9330", cfg("192.168.1.10/32"), 9330))
        assertNull("a DNS server is there", AwayAddress.better("http://hearth.fritz.box:9330", cfg("192.168.1.0/24", "DNS = 192.168.1.1"), 9330))
        val named = cfg("192.168.1.10/32", extra = "#homenet-host = hearth.example.org 192.168.1.10")
        assertTrue(AwayAddress.reaches("https://Hearth.example.org:443", named))
    }

    @Test
    fun aWholeNetworkNamesNoServer() {
        val c = cfg("192.168.1.0/24")
        assertFalse(AwayAddress.reaches("https://hearth.example.org:443", c))
        assertNull(AwayAddress.better("https://hearth.example.org:443", c, 9330))
    }

    @Test
    fun onlyLoginsMove() {
        assertEquals(listOf("hearth_session=a", "hearth_key=b"), AwayAddress.logins("x=1; hearth_session=a;hearth_key=b; hearth_sso=off"))
        assertEquals(emptyList<String>(), AwayAddress.logins("hearth_session="))
        assertEquals(emptyList<String>(), AwayAddress.logins(null))
    }
}
