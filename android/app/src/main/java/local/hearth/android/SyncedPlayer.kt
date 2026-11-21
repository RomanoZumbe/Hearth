package local.hearth.android

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTimestamp
import android.media.AudioTrack
import android.util.Log
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.math.abs
import kotlin.math.roundToLong

/**
 * Plays timestamped PCM so that each chunk is heard at its server play-at time, like the
 * Linux endpoint's synced sink: AudioTrack.getTimestamp() tells when a written frame reaches the
 * speaker; errors above 20 ms are fixed at once (silence or skipped frames), smaller drift is
 * low-passed and corrected one frame at a time.
 */
class SyncedPlayer(private val ctx: Context) {
    private class Chunk(val playAtServer: Long, val samples: FloatArray, val gen: Int)

    /** Server clock minus local clock (ns); set by the endpoint client. */
    @Volatile var offsetNs: () -> Long = { 0L }

    private val queue = LinkedBlockingQueue<Chunk>()
    @Volatile private var gen = 0
    @Volatile private var rate = 0
    @Volatile private var channels = 0
    @Volatile private var released = false
    @Volatile private var muted = false
    private var track: AudioTrack? = null
    private var written = 0L
    private var smoothErr = 0.0
    private var lastUnderruns = 0

    // Playback health for the server's signal path (HEP Status). Totals only grow.
    @Volatile private var dropouts = 0L
    @Volatile private var dropoutMs = 0.0
    @Volatile private var bufferedMs: Double? = null
    @Volatile private var syncErrorMs: Double? = null

    /** Status for the server (same fields as the server's SinkStats). */
    fun statusJson(): org.json.JSONObject {
        val j = org.json.JSONObject().put("dropouts", dropouts).put("dropout_ms", dropoutMs).put("interruptions", 0)
        bufferedMs?.let { j.put("buffered_ms", it) }
        syncErrorMs?.let { j.put("sync_error_ms", it) }
        return j
    }

    private fun noteDropout(frames: Long, rate: Int) {
        dropouts++
        dropoutMs += frames * 1000.0 / rate
    }
    private var focus: AudioFocusRequest? = null
    private val audio = ctx.getSystemService(AudioManager::class.java)
    private val ts = AudioTimestamp()
    // Sync statistics, logged every 10 s (adb logcat -s HearthPlayer).
    private var statErrSum = 0.0
    private var statErrMax = 0L
    private var statN = 0
    private var statHard = 0
    private var statSoft = 0
    private var statAt = 0L

    private val thread = thread(name = "hep-play", priority = Thread.MAX_PRIORITY) { run() }

    fun configure(rate: Int, channels: Int) {
        if (rate == this.rate && channels == this.channels) return
        Log.i(TAG, "stream $rate Hz, $channels ch")
        this.rate = rate
        this.channels = channels
        gen++ // the writer rebuilds the AudioTrack
    }

    fun enqueue(playAtServer: Long, samples: FloatArray) {
        if (!released) queue.put(Chunk(playAtServer, samples, gen))
    }

    /** Drop everything buffered (pause, seek, skip, disconnect). */
    fun flush() {
        gen++
        queue.clear()
    }

    fun release() {
        released = true
        flush()
        thread.interrupt()
    }

    private fun run() {
        var myGen = -1
        try {
            while (!released) {
                val c = queue.poll(500, TimeUnit.MILLISECONDS)
                if (c == null) {
                    // Idle: stop the track (and give audio focus back) once nothing arrives.
                    if (track != null && queue.isEmpty()) stopTrack()
                    continue
                }
                if (c.gen != gen) continue
                if (c.gen != myGen || track == null) {
                    stopTrack()
                    startTrack()
                    myGen = c.gen
                }
                write(c)
            }
        } catch (_: InterruptedException) {
        } finally {
            stopTrack()
        }
    }

    private fun startTrack() {
        val r = rate.takeIf { it > 0 } ?: 48_000
        val mask = if (channels == 1) AudioFormat.CHANNEL_OUT_MONO else AudioFormat.CHANNEL_OUT_STEREO
        val fmt = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_FLOAT).setSampleRate(r).setChannelMask(mask).build()
        val attrs = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build()
        val min = AudioTrack.getMinBufferSize(r, mask, AudioFormat.ENCODING_PCM_FLOAT)
        val t = AudioTrack.Builder()
            .setAudioAttributes(attrs)
            .setAudioFormat(fmt)
            .setBufferSizeInBytes(maxOf(min * 2, r * (if (channels == 1) 1 else 2) * 4 / 10)) // ≥100 ms
            .setTransferMode(AudioTrack.MODE_STREAM)
            .build()
        t.play()
        track = t
        written = 0
        smoothErr = 0.0
        lastUnderruns = 0
        requestFocus(attrs)
    }

    private fun stopTrack() {
        track?.let { runCatching { it.pause(); it.flush(); it.release() } }
        track = null
        bufferedMs = null
        syncErrorMs = null
        focus?.let { audio.abandonAudioFocusRequest(it) }
        focus = null
    }

    /** Calls or other apps take over: go quiet (the stream keeps its timing). */
    private fun requestFocus(attrs: AudioAttributes) {
        val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(attrs)
            .setWillPauseWhenDucked(false)
            .setOnAudioFocusChangeListener { change ->
                muted = change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT
            }
            .build()
        focus = req
        muted = audio.requestAudioFocus(req) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED
    }

    private fun write(c: Chunk) {
        val t = track ?: return
        val ch = if (channels == 1) 1 else 2
        val r = rate.takeIf { it > 0 } ?: 48_000
        var data = c.samples
        var frames = data.size / ch
        if (frames == 0) return
        val due = c.playAtServer - offsetNs() // local time the first frame should be heard
        val now = System.nanoTime()
        // When would the next written frame be heard?
        val heardAt = if (written > 0 && t.getTimestamp(ts) && ts.framePosition > 0) {
            ts.nanoTime + ((written - ts.framePosition) * 1_000_000_000.0 / r).roundToLong()
        } else {
            now + latencyGuessNs(t, r)
        }
        val err = heardAt - due // > 0: late, < 0: early
        // The first second aligns the stream (the first real timestamp replaces the guess).
        val settled = written > r
        if (written > 0) bufferedMs = (heardAt - now) / 1e6
        // Underruns followed by more audio were gaps (the end of a stream doesn't count).
        val u = t.underrunCount
        if (u > lastUnderruns && settled) {
            dropouts += (u - lastUnderruns)
            dropoutMs += (u - lastUnderruns) * 10.0 // the size of a gap isn't reported; count ~10 ms each
        }
        lastUnderruns = u
        if (written > 0) {
            statErrSum += abs(err); statN++; statErrMax = maxOf(statErrMax, abs(err))
            if (now - statAt > 10_000_000_000L) {
                if (statN > 0) Log.i(TAG, "sync: avg error %.2f ms, max %.2f ms, %d hard and %d one-frame corrections in 10 s"
                    .format(statErrSum / statN / 1e6, statErrMax / 1e6, statHard, statSoft))
                statErrSum = 0.0; statErrMax = 0; statN = 0; statHard = 0; statSoft = 0; statAt = now
            }
        }
        var offset = 0
        when {
            err < -HARD_NS -> { // early: pad with silence
                val pad = ((-err) * r / 1_000_000_000L).toInt().coerceAtMost(r) // at most 1 s
                writeAll(t, FloatArray(pad * ch))
                written += pad
                smoothErr = 0.0
                statHard++
                if (settled) noteDropout(pad.toLong(), r)
            }
            err > HARD_NS -> { // late: skip frames (or the whole chunk)
                val skip = (err * r / 1_000_000_000L).toInt()
                if (settled) noteDropout(minOf(skip, frames).toLong(), r)
                if (skip >= frames) return
                offset = skip
                smoothErr = 0.0
                statHard++
            }
            else -> {
                smoothErr = smoothErr * 0.95 + err * 0.05
                syncErrorMs = smoothErr / 1e6
                if (abs(smoothErr) > SOFT_NS) {
                    statSoft++
                    if (smoothErr > 0 && frames > 1) {
                        offset = 1 // drop one frame
                    } else if (smoothErr < 0) { // repeat one frame
                        val d = FloatArray(data.size + ch)
                        System.arraycopy(data, 0, d, 0, ch)
                        System.arraycopy(data, 0, d, ch, data.size)
                        data = d
                        frames += 1
                    }
                    smoothErr -= (if (smoothErr > 0) 1 else -1) * 1_000_000_000.0 / r
                }
            }
        }
        val start = offset * ch
        if (muted) {
            writeAll(t, FloatArray(data.size - start))
        } else {
            writeAll(t, data, start)
        }
        written += frames - offset
    }

    private fun writeAll(t: AudioTrack, data: FloatArray, start: Int = 0) {
        var off = start
        while (off < data.size && !released) {
            val n = t.write(data, off, data.size - off, AudioTrack.WRITE_BLOCKING)
            if (n <= 0) break
            off += n
        }
    }

    /** Before the first timestamp: assume the track buffer plus a little hardware latency. */
    private fun latencyGuessNs(t: AudioTrack, r: Int): Long =
        (t.bufferSizeInFrames.toLong() * 1_000_000_000L / r) + 20_000_000L

    companion object {
        private const val TAG = "HearthPlayer"
        private const val HARD_NS = 20_000_000L
        private const val SOFT_NS = 1_000_000.0
    }
}
