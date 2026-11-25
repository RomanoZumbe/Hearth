package local.hearth.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MediaInfoTest {
    @Test
    fun json() {
        val m = MediaInfo("Song \"A\"", "Band\\Guest", "Album\nOne", durationMs = 215000, positionMs = 42000, playing = true, player = "Spotify", artB64 = "AAEC")
        assertEquals(
            "{\"dev\":\"capture\",\"source\":\"android\",\"title\":\"Song \\\"A\\\"\",\"artist\":\"Band\\\\Guest\",\"album\":\"Album\\nOne\"," +
                "\"duration_ms\":215000,\"position_ms\":42000,\"playing\":true,\"player\":\"Spotify\",\"art\":\"AAEC\"}",
            m.toJson(),
        )
    }

    @Test
    fun leavesOutWhatIsUnknown() {
        val m = MediaInfo("A video", durationMs = 0, positionMs = null, playing = false, player = " ")
        assertEquals("{\"dev\":\"capture\",\"source\":\"android\",\"title\":\"A video\",\"artist\":\"\",\"album\":\"\",\"playing\":false}", m.toJson())
        assertEquals("\"\\u0001x\"", MediaInfo.quote("\u0001x"))
    }

    @Test
    fun sameTrackIgnoresPosition() {
        val a = MediaInfo("A", "B", positionMs = 1000, playing = true)
        assertTrue(a.sameAs(a.copy(positionMs = 9000)))
        assertFalse(a.sameAs(a.copy(playing = false)))
        assertFalse(a.sameAs(a.copy(title = "C")))
        assertFalse(a.sameAs(null))
    }
}
