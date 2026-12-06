package local.hearth.android

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import java.util.Base64
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The phone's microphone for measuring speakers (the Room correction plugin's "this phone"),
 * recorded natively: the app's page is plain HTTP, where a WebView has no getUserMedia. Like
 * the calibrator: 48 kHz mono, the unprocessed source (no automatic gain, noise suppression or
 * echo cancellation), else voice recognition, which also skips those.
 */
object MicRecorder {
    const val RATE = 48_000
    const val MAX_SECONDS = 40.0
    private val busy = AtomicBoolean(false)

    /** Record `seconds` (at most [MAX_SECONDS]); `{"rate", "samples": base64 16-bit LE mono}` or `{"error"}`. */
    @SuppressLint("MissingPermission") // the activity asks for RECORD_AUDIO first
    fun record(seconds: Double): JSONObject {
        if (!seconds.isFinite() || seconds <= 0) return JSONObject().put("error", "seconds: more than 0")
        if (!busy.compareAndSet(false, true)) return JSONObject().put("error", "the microphone is already recording")
        try {
            val total = (minOf(seconds, MAX_SECONDS) * RATE).toInt()
            val min = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
            val size = maxOf(min * 4, RATE)
            val rec = AudioRecord(MediaRecorder.AudioSource.UNPROCESSED, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, size)
                .takeIf { it.state == AudioRecord.STATE_INITIALIZED }
                ?: AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, size)
            if (rec.state != AudioRecord.STATE_INITIALIZED) {
                rec.release()
                return JSONObject().put("error", "the microphone can't record at 48 kHz on this phone")
            }
            val pcm = ShortArray(total)
            var n = 0
            rec.startRecording()
            try {
                while (n < total) {
                    val r = rec.read(pcm, n, minOf(4800, total - n))
                    if (r <= 0) break
                    n += r
                }
            } finally {
                rec.stop()
                rec.release()
            }
            if (n == 0) return JSONObject().put("error", "the microphone gave no audio")
            return JSONObject().put("rate", RATE).put("samples", encode(pcm, n))
        } catch (e: Exception) {
            return JSONObject().put("error", e.message ?: e.toString())
        } finally {
            busy.set(false)
        }
    }

    /** The first `n` samples as base64 16-bit little-endian (what the plugin uploads). */
    fun encode(pcm: ShortArray, n: Int): String {
        val bytes = ByteArray(n * 2)
        for (i in 0 until n) {
            val v = pcm[i].toInt()
            bytes[2 * i] = (v and 0xff).toByte()
            bytes[2 * i + 1] = ((v shr 8) and 0xff).toByte()
        }
        return Base64.getEncoder().encodeToString(bytes)
    }
}
