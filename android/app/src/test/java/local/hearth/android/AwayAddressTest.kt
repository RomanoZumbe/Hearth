package local.hearth.android

import de.romanozumbe.homenet.WgConfig
import okhttp3.HttpUrl.Companion.toHttpUrl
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
    fun anAccessThatNamesTheServerIsUsedOverHttps() {
        val c = cfg("192.168.1.10/32", extra = "#homenet-host = hearth.example.org 192.168.1.10")
        assertEquals("https://hearth.example.org", AwayAddress.better("http://192.168.1.10:9330", c, 9330))
        assertEquals("https://hearth.example.org", AwayAddress.better("http://hearth.example.org:9330", c, 9330))
        assertEquals("another name", "https://hearth.example.org", AwayAddress.better("https://music.example.org", c, 9330))
        assertEquals("another port", "https://hearth.example.org", AwayAddress.better("https://hearth.example.org:8443", c, 9330))
        assertNull(AwayAddress.better("https://hearth.example.org", c, 9330))
        assertNull(AwayAddress.better("https://hearth.example.org:443", c, 9330))
        assertNull("no name came with it", AwayAddress.named(cfg("192.168.1.10/32")))
    }

    @Test
    fun anHttpsAddressKeepsItsOwnPort() {
        assertEquals("https://hearth.example.org", Prefs.normalize("https://hearth.example.org/"))
        assertEquals("https://hearth.example.org:8443", Prefs.normalize("https://hearth.example.org:8443"))
        assertEquals("http://192.168.1.10:9330", Prefs.normalize("192.168.1.10"))
    }

    @Test
    fun tracksQueuedBeforeTheChangeFollowTheServer() {
        fun f(url: String, before: String? = "http://192.168.1.10:9330") = PhoneCache.follow(url.toHttpUrl(), before, "https://hearth.example.org").toString()
        assertEquals("https://hearth.example.org/api/tracks/7/file?v=1", f("http://192.168.1.10:9330/api/tracks/7/file?v=1"))
        assertEquals("https://hearth.example.org/api/tracks/7/file", f("https://hearth.example.org/api/tracks/7/file"))
        assertEquals("http://192.168.1.10:8000/x", f("http://192.168.1.10:8000/x"))
        assertEquals("http://192.168.1.10:9330/x", f("http://192.168.1.10:9330/x", before = null))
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
