package local.hearth.android

import android.annotation.SuppressLint
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.os.Process
import android.util.Log
import kotlin.concurrent.thread

/**
 * Records what other apps play (Android 10+ playback capture) and hands it to [sink] in 20 ms
 * blocks of interleaved 16-bit PCM. Hearth's own playback is excluded, so a phone that is also a
 * Hearth speaker doesn't feed its stream back. Apps can opt out of being captured (many DRM
 * apps do); calls are never captured.
 */
class PhoneCapture(
    projection: MediaProjection,
    private val rate: Int,
    private val channels: Int,
    private val sink: (ShortArray, Int) -> Unit,
) {
    @Volatile private var running = true
    private val record: AudioRecord
    private val worker: Thread

    init {
        val config = AudioPlaybackCaptureConfiguration.Builder(projection)
            .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
            .addMatchingUsage(AudioAttributes.USAGE_GAME)
            .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
            .apply { if (!Prefs.captureIncludeSelf) excludeUid(Process.myUid()) }
            .build()
        val mask = if (channels == 1) AudioFormat.CHANNEL_IN_MONO else AudioFormat.CHANNEL_IN_STEREO
        val fmt = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate).setChannelMask(mask).build()
        val min = AudioRecord.getMinBufferSize(rate, mask, AudioFormat.ENCODING_PCM_16BIT)
        record = buildRecord(config, fmt, maxOf(min * 2, rate * channels * 2 / 5))
        record.startRecording()
        worker = thread(name = "capture", priority = Thread.MAX_PRIORITY) { run() }
        Log.i(TAG, "capturing phone audio: $rate Hz, $channels ch")
    }

    @SuppressLint("MissingPermission") // RECORD_AUDIO is requested before capture is offered
    private fun buildRecord(config: AudioPlaybackCaptureConfiguration, fmt: AudioFormat, bytes: Int) =
        AudioRecord.Builder().setAudioPlaybackCaptureConfig(config).setAudioFormat(fmt).setBufferSizeInBytes(bytes).build()

    private fun run() {
        val block = ShortArray(rate / 50 * channels) // 20 ms, what the server expects per message
        var filled = 0
        while (running) {
            val n = record.read(block, filled, block.size - filled)
            if (n < 0) {
                Log.w(TAG, "capture read failed: $n")
                break
            }
            filled += n
            if (filled == block.size) {
                sink(block, block.size)
                filled = 0
            }
        }
    }

    fun stop() {
        running = false
        runCatching { record.stop() }
        worker.join(500)
        record.release()
        Log.i(TAG, "capture stopped")
    }

    companion object {
        private const val TAG = "HearthCapture"
    }
}
