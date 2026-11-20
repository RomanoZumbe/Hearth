package local.hearth.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Frames written by the server's encoder (flac.rs `android_fixture`) decode bit-exactly. */
class FlacDecoderTest {
    private fun res(name: String) = javaClass.classLoader!!.getResourceAsStream(name)!!.readBytes()

    @Test
    fun decodesServerFrames() {
        val flac = res("frames.flac")
        val want = ByteBuffer.wrap(res("frames.s32")).order(ByteOrder.LITTLE_ENDIAN).asIntBuffer()
        val got = FlacDecoder.decode(flac)
        assertEquals(want.remaining(), got.size)
        for (i in got.indices) assertEquals("sample $i", want.get(i), Math.round(got[i] * 8_388_608.0).toInt())
        // inside a larger buffer (as in the endpoint client)
        val framed = ByteArray(9) + flac + ByteArray(3)
        assertEquals(got.size, FlacDecoder.decode(framed, 9, 9 + flac.size).size)
    }

    @Test
    fun rejectsCorruption() {
        val flac = res("frames.flac")
        flac[flac.size / 3] = (flac[flac.size / 3].toInt() xor 0x20).toByte()
        assertThrows(FlacDecoder.FlacException::class.java) { FlacDecoder.decode(flac) }
    }
}
