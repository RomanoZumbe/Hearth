package local.hearth.android

import de.romanozumbe.homenet.ProbeResult
import de.romanozumbe.homenet.Route
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Access from away: is it our Hearth (`/api/status`'s id), when to carry on, what the WebView's door lets through. */
class AwayIdentityTest {
    private val ours = """{"name":"Hearth","id":"abc123","server_name":"Keller","authorized":false,"library":null}"""

    @Test
    fun ourServerByItsId() {
        assertEquals(ProbeResult.OK to "abc123", ServerIdentity.judge(200, ours, "abc123"))
    }

    @Test
    fun anotherHearthAtTheSameAddress() {
        assertEquals(ProbeResult.WRONG_SERVER, ServerIdentity.judge(200, ours, "other").first)
    }

    @Test
    fun idNotKnownYetAnyHearthTeachesIt() {
        assertEquals(ProbeResult.OK to "abc123", ServerIdentity.judge(200, ours, null))
    }

    @Test
    fun oldServerWithoutAnId() {
        assertEquals(ProbeResult.OK to null, ServerIdentity.judge(200, """{"name":"Hearth","library":{}}""", "abc123"))
    }

    @Test
    fun somethingElseAnswers() {
        assertEquals(ProbeResult.WRONG_SERVER, ServerIdentity.judge(200, "<html>FRITZ!Box</html>", null).first)
        assertEquals(ProbeResult.WRONG_SERVER, ServerIdentity.judge(200, """{"name":"Jellyfin"}""", null).first)
        assertEquals(ProbeResult.WRONG_SERVER, ServerIdentity.judge(404, "not found", null).first)
    }

    @Test
    fun noAnswerOrServerTroubleIsUnreachable() {
        assertEquals(ProbeResult.UNREACHABLE to null, ServerIdentity.judge(null, null, "abc123"))
        assertEquals(ProbeResult.UNREACHABLE, ServerIdentity.judge(502, "bad gateway", "abc123").first)
    }

    @Test
    fun carryOnWhenReachableAgainOrOnTheOtherPath() {
        assertTrue("first decision", ServerIdentity.carryOn(null, Route.DIRECT))
        assertTrue("offline → tunnel", ServerIdentity.carryOn(Route.OFFLINE, Route.TUNNEL))
        assertTrue("offline → direct", ServerIdentity.carryOn(Route.OFFLINE, Route.DIRECT))
        assertTrue("direct → tunnel (left home)", ServerIdentity.carryOn(Route.DIRECT, Route.TUNNEL))
        assertTrue("tunnel → direct (back home)", ServerIdentity.carryOn(Route.TUNNEL, Route.DIRECT))
        assertFalse("same path", ServerIdentity.carryOn(Route.TUNNEL, Route.TUNNEL))
        assertFalse("gone", ServerIdentity.carryOn(Route.TUNNEL, Route.OFFLINE))
    }

    @Test
    fun webDoorOnlyTheServersWebPort() {
        assertTrue(WebDoor.isServer("192.168.178.20", 9330, "192.168.178.20", 9330))
        assertTrue(WebDoor.isServer("Hearth.fritz.box.", 9330, "hearth.fritz.box", 9330))
        assertTrue(WebDoor.isServer("[fd00::0:1]", 9330, "fd00::1", 9330))
        assertFalse("another port of the server", WebDoor.isServer("192.168.178.20", 22, "192.168.178.20", 9330))
        assertFalse("another host at home", WebDoor.isServer("192.168.178.1", 9330, "192.168.178.20", 9330))
        assertFalse(WebDoor.isServer("nas.fritz.box", 9330, "hearth.fritz.box", 9330))
    }

    @Test
    fun noIdFromGarbage() {
        assertNull(ServerIdentity.judge(200, "{", null).second)
    }
}
