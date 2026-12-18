package local.hearth.android

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.AudioTimestamp
import android.media.MediaRecorder
import android.net.Uri
import android.util.Log
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.TimeUnit
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.ln
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Measures one speaker's delay with the microphone: syncs the clock with the server (a short
 * endpoint connection that registers nothing), records while the server plays five chirps,
 * finds them by cross-correlation and reports when each was heard (server clock). The server
 * turns that into the speaker's latency (see the server's `calibrate.rs`).
 */
object Calibrator {
    private const val TAG = "HearthCalibrate"
    private const val RATE = 48_000

    /** Blocking; returns the server's JSON answer (or {"error": …}). */
    fun run(ctx: Context, outputId: String): JSONObject = runCatching { measure(ctx, outputId) }
        .getOrElse { JSONObject().put("error", it.message ?: it.toString()) }

    @SuppressLint("MissingPermission") // requested by the activity before calling
    private fun measure(ctx: Context, outputId: String): JSONObject {
        val server = Prefs.server(ctx) ?: error("no server")
        val key = Prefs.accessKey(ctx)
        val away = AwayNet.get(ctx)
        val http = away.install(OkHttpClient.Builder()).readTimeout(20, TimeUnit.SECONDS).build()
        fun post(path: String, body: JSONObject): JSONObject {
            val req = Request.Builder().url(server + path)
                .apply { if (key != null) header("Authorization", "Bearer $key") }
                .post(body.toString().toRequestBody("application/json".toMediaType())).build()
            http.newCall(req).execute().use { r ->
                val j = JSONObject(r.body?.string()?.takeIf { it.isNotBlank() } ?: "{}")
                if (!r.isSuccessful) error(j.optString("error", "HTTP ${r.code}"))
                return j
            }
        }

        // 1. Clock offset to the server, via a time-sync-only endpoint connection.
        val host = Uri.parse(server).host ?: error("bad server address")
        val dummy = SyncedPlayer(ctx)
        val clock = EndpointClient(host, Prefs.endpointPort(ctx), "calibration-" + EndpointService.endpointId(ctx),
            "calibration", key, dummy, playback = false, capture = false, onStatus = {},
            sockets = away.socketFactory, resolve = { away.dns.lookup(it).first() })
        clock.start()
        try {
            val t0 = System.currentTimeMillis()
            while (!clock.synced && System.currentTimeMillis() - t0 < 5000) Thread.sleep(50)
            if (!clock.synced) error("couldn't sync the clock with the server")
            Thread.sleep(1200) // let the burst of time samples settle on the best one

            // 2. Record while the server plays the signal.
            val min = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
            val rec = AudioRecord(MediaRecorder.AudioSource.UNPROCESSED, RATE, AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT, maxOf(min * 4, RATE))
                .takeIf { it.state == AudioRecord.STATE_INITIALIZED }
                ?: AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, RATE, AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT, maxOf(min * 4, RATE))
            val total = RATE * 12 // 12 s: 6.5 s signal + up to ~5 s device delay
            val pcm = ShortArray(total)
            var n = 0
            val ts = AudioTimestamp()
            var tsFrame = -1L
            var tsNano = 0L
            rec.startRecording()
            val signal: JSONObject
            try {
                signal = post("/api/outputs/${Uri.encode(outputId)}/calibration", JSONObject())
                while (n < total) {
                    val r = rec.read(pcm, n, minOf(4800, total - n))
                    if (r <= 0) break
                    n += r
                    if (rec.getTimestamp(ts, AudioTimestamp.TIMEBASE_MONOTONIC) == AudioRecord.SUCCESS && ts.framePosition > 0) {
                        tsFrame = ts.framePosition
                        tsNano = ts.nanoTime
                    }
                }
            } finally {
                rec.stop()
                rec.release()
            }
            if (tsFrame < 0) error("the microphone gave no timestamps")

            // 3. Find the chirps; convert to server time.
            val onsetsIdx = findChirps(pcm, n, signal.optInt("chirp_ms", 60), signal.optDouble("f0", 1000.0), signal.optDouble("f1", 6000.0))
            val offset = clock.offsetNs.get()
            val onsets = JSONArray()
            for (i in onsetsIdx) onsets.put(tsNano + ((i - tsFrame) * 1_000_000_000L) / RATE + offset)
            Log.i(TAG, "found ${onsetsIdx.size} chirp candidates")
            return post("/api/outputs/${Uri.encode(outputId)}/calibration/result",
                JSONObject().put("starts_at", signal.getLong("starts_at")).put("onsets", onsets))
        } finally {
            clock.stop()
        }
    }

    /** Same chirp as the server: log sweep f0→f1 with a Hann envelope. */
    private fun chirp(ms: Int, f0: Double, f1: Double): DoubleArray {
        val len = RATE * ms / 1000
        val dur = ms / 1000.0
        val k = ln(f1 / f0)
        return DoubleArray(len) { i ->
            val t = i.toDouble() / RATE
            val phase = 2 * Math.PI * f0 * dur / k * (exp(t / dur * k) - 1)
            (0.5 - 0.5 * cos(2 * Math.PI * i / (len - 1))) * sin(phase)
        }
    }

    /** Sample indices where a chirp starts: peaks of the cross-correlation, at least 400 ms apart. */
    fun findChirps(pcm: ShortArray, n: Int, ms: Int, f0: Double, f1: Double): List<Long> {
        val ref = chirp(ms, f0, f1)
        var size = 1
        while (size < n + ref.size) size = size shl 1
        val xr = DoubleArray(size); val xi = DoubleArray(size)
        for (i in 0 until n) xr[i] = pcm[i] / 32768.0
        val cr = DoubleArray(size); val ci = DoubleArray(size)
        for (i in ref.indices) cr[i] = ref[i]
        fft(xr, xi, false); fft(cr, ci, false)
        for (i in 0 until size) { // X · conj(C)
            val re = xr[i] * cr[i] + xi[i] * ci[i]
            val im = xi[i] * cr[i] - xr[i] * ci[i]
            xr[i] = re; xi[i] = im
        }
        fft(xr, xi, true)
        val corr = DoubleArray(n) { kotlin.math.abs(xr[it]) }
        val max = corr.maxOrNull() ?: return emptyList()
        if (max <= 0.0) return emptyList()
        val gap = RATE * 4 / 10
        // Greedy: strongest peaks first, skipping anything near an already chosen one.
        val order = corr.indices.filter { corr[it] > max * 0.25 }.sortedByDescending { corr[it] }
        val picked = ArrayList<Int>()
        for (i in order) {
            if (picked.size >= 8) break
            if (picked.none { kotlin.math.abs(it - i) < gap }) picked += i
        }
        return picked.sorted().map { it.toLong() }
    }

    private fun fft(re: DoubleArray, im: DoubleArray, inverse: Boolean) {
        val n = re.size
        var j = 0
        for (i in 1 until n) {
            var bit = n shr 1
            while (j and bit != 0) { j = j xor bit; bit = bit shr 1 }
            j = j or bit
            if (i < j) { var t = re[i]; re[i] = re[j]; re[j] = t; t = im[i]; im[i] = im[j]; im[j] = t }
        }
        var len = 2
        while (len <= n) {
            val ang = 2 * Math.PI / len * (if (inverse) 1 else -1)
            val wr = cos(ang); val wi = sin(ang)
            var s = 0
            while (s < n) {
                var cr = 1.0; var ci = 0.0
                for (k in 0 until len / 2) {
                    val a = s + k; val b = a + len / 2
                    val tr = re[b] * cr - im[b] * ci
                    val ti = re[b] * ci + im[b] * cr
                    re[b] = re[a] - tr; im[b] = im[a] - ti
                    re[a] += tr; im[a] += ti
                    val ncr = cr * wr - ci * wi
                    ci = cr * wi + ci * wr; cr = ncr
                }
                s += len
            }
            len = len shl 1
        }
        if (inverse) for (i in 0 until n) { re[i] /= n; im[i] /= n }
    }

    @Suppress("unused")
    private fun rms(x: DoubleArray) = sqrt(x.sumOf { it * it } / x.size)
}
