package local.hearth.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class AwayServiceTest {
    @Test
    fun onlyAnHttpsServiceIsOffered() {
        assertEquals("https://access.example.org", AwayNet.serviceIn("""{"name":"Hearth","away_service":"https://access.example.org/"}"""))
        assertNull("not set", AwayNet.serviceIn("""{"name":"Hearth","away_service":null}"""))
        assertNull("an older server", AwayNet.serviceIn("""{"name":"Hearth"}"""))
        assertNull("the login must not travel in the clear", AwayNet.serviceIn("""{"away_service":"http://access.example.org"}"""))
        assertNull(AwayNet.serviceIn("<html>"))
    }
}
