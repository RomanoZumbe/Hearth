package local.hearth.android

import org.junit.Assert.assertArrayEquals
import org.junit.Test
import java.util.Base64

class MicRecorderTest {
    @Test
    fun samplesAreBase64LittleEndian16Bit() {
        val pcm = shortArrayOf(1, -2, 0x1234, Short.MIN_VALUE, Short.MAX_VALUE, 99)
        // only the first n samples
        val bytes = Base64.getDecoder().decode(MicRecorder.encode(pcm, 5))
        assertArrayEquals(byteArrayOf(1, 0, -2, -1, 0x34, 0x12, 0, -128, -1, 127), bytes)
    }
}
