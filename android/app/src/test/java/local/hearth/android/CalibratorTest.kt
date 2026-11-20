package local.hearth.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.ln
import kotlin.math.sin

class CalibratorTest {
    private fun chirp(i: Int): Double { // same formula as the server's calibrate.rs
        val len = 48_000 * 60 / 1000
        if (i >= len) return 0.0
        val t = i / 48_000.0; val dur = 0.06; val k = ln(6.0)
        val phase = 2 * Math.PI * 1000.0 * dur / k * (exp(t / dur * k) - 1)
        return 0.5 * (0.5 - 0.5 * cos(2 * Math.PI * i / (len - 1))) * sin(phase)
    }

    @Test
    fun findsChirpsInNoiseAndEcho() {
        val rnd = java.util.Random(7)
        val n = 48_000 * 8
        val pcm = DoubleArray(n) { rnd.nextGaussian() * 0.02 } // room noise
        val starts = listOf(60_000, 108_000, 156_000, 204_000, 252_000) // 1 s apart, 1.25 s "latency"
        for (s in starts) for (i in 0 until 2880) {
            pcm[s + i] += 0.2 * chirp(i)               // quiet direct sound
            pcm[s + 720 + i] += 0.08 * chirp(i)        // echo 15 ms later
        }
        val shorts = ShortArray(n) { (pcm[it].coerceIn(-1.0, 1.0) * 32767).toInt().toShort() }
        val found = Calibrator.findChirps(shorts, n, 60, 1000.0, 6000.0)
        assertEquals(5, found.size)
        for ((f, s) in found.zip(starts)) assertTrue("found $f, expected $s", kotlin.math.abs(f - s) <= 2)
    }
}
