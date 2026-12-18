package local.hearth.android

import android.util.Log
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.ArrayDeque
import java.util.concurrent.atomic.AtomicLong
import kotlin.concurrent.thread

/**
 * Hearth endpoint protocol (HEP v1, see the server's `src/proto.rs`): the phone connects to the
 * server over TCP, keeps its clock aligned with NTP-style exchanges and receives timestamped
 * PCM, which [SyncedPlayer] plays at the right moment. Reconnects on its own until stopped.
 */
class EndpointClient(
    private val host: String,
    private val port: Int,
    private val id: String,
    private val name: String,
    private val key: String?,
    private val player: SyncedPlayer,
    /** Appear as an output (phone as speaker). */
    private val playback: Boolean,
    /** Offer the phone's audio as a live input. */
    private val capture: Boolean,
    private val onStatus: (String) -> Unit,
    /** The server wants the phone's audio (rate, channels) / no longer wants it. */
    private val onCaptureStart: (Int, Int) -> Unit = { _, _ -> },
    private val onCaptureStop: () -> Unit = {},
    /** Sockets and names: through the tunnel when away (AwayNet), plain ones by default. */
    private val sockets: javax.net.SocketFactory = javax.net.SocketFactory.getDefault(),
    private val resolve: (String) -> java.net.InetAddress = { java.net.InetAddress.getByName(it) },
) {
    @Volatile private var out: OutputStream? = null
    private val sendLock = Any()

    /** Send captured audio (interleaved 16-bit) to the server; dropped while disconnected. */
    fun sendCapture(samples: ShortArray, count: Int) {
        val o = out ?: return
        val b = le(count * 2)
        for (i in 0 until count) b.putShort(samples[i])
        runCatching { synchronized(sendLock) { writeFrame(o, 11, b.array()) } }
    }

    /** Tell the server what the phone plays (InputMeta, HEP 28, JSON); dropped while disconnected. */
    fun sendMeta(json: String) {
        val o = out ?: return
        runCatching { synchronized(sendLock) { writeFrame(o, 28, json.toByteArray(Charsets.UTF_8)) } }
    }

    @Volatile private var running = false
    @Volatile private var socket: Socket? = null
    private var worker: Thread? = null

    /** Server clock minus local clock (ns), from the lowest-RTT recent sample. */
    val offsetNs = AtomicLong(0)
    @Volatile var synced = false
        private set

    fun start() {
        if (running) return
        running = true
        worker = thread(name = "hep") {
            while (running) {
                try {
                    session()
                } catch (e: Exception) {
                    if (running) Log.i(TAG, "connection ended: $e")
                }
                player.flush()
                synced = false
                if (running) {
                    onStatus("connecting")
                    Thread.sleep(3000)
                }
            }
        }
    }

    fun stop() {
        running = false
        runCatching { socket?.close() }
        worker?.interrupt()
        player.release()
        onStatus("off")
    }

    private fun session() {
        onStatus("connecting")
        val s = sockets.createSocket()
        s.tcpNoDelay = true
        s.connect(InetSocketAddress(resolve(host), port), 5000)
        s.soTimeout = 15_000
        socket = s
        val bout = BufferedOutputStream(s.getOutputStream())
        out = bout
        fun send(type: Int, payload: ByteArray) = synchronized(sendLock) { writeFrame(bout, type, payload) }

        val hello = JSONObject()
            .put("protocol", 1).put("id", id).put("name", name)
            .put("version", BuildConfigVersion).put("max_rate", MAX_RATE)
            .put("capture", capture).put("playback", playback)
            .put("format", "flac") // lossless 24-bit, about a third of f32's traffic
            .apply { if (key != null) put("key", key) }
        send(1, hello.toString().toByteArray())

        // Time requests: a quick burst at the start, then once a second (also the keepalive).
        val pinger = thread(name = "hep-time") {
            var n = 0
            try {
                while (running && !s.isClosed) {
                    send(3, le(8).putLong(System.nanoTime()).array())
                    n++
                    Thread.sleep(if (n < 20) 50 else 1000)
                }
            } catch (_: Exception) {
            }
        }

        val input = DataInputStream(BufferedInputStream(s.getInputStream(), 1 shl 16))
        val samples = ArrayDeque<Pair<Long, Long>>() // (rtt, offset)
        var lastStatus = 0L
        try {
            while (running) {
                val len = Integer.reverseBytes(input.readInt())
                if (len <= 0 || len > MAX_FRAME) throw EOFException("bad frame length $len")
                val buf = ByteArray(len)
                input.readFully(buf)
                val type = buf[0].toInt() and 0xff
                val p = ByteBuffer.wrap(buf, 1, len - 1).order(ByteOrder.LITTLE_ENDIAN)
                when (type) {
                    2 -> onStatus("connected")
                    4 -> { // TimeResp t1 t2 t3
                        val t4 = System.nanoTime()
                        // Playback health every ~2 s (time responses arrive once a second).
                        if (playback && t4 - lastStatus > 2_000_000_000L) {
                            lastStatus = t4
                            send(15, player.statusJson().toString().toByteArray())
                        }
                        val t1 = p.long; val t2 = p.long; val t3 = p.long
                        val rtt = (t4 - t1) - (t3 - t2)
                        if (rtt >= 0) {
                            samples.addLast(rtt to ((t2 - t1) + (t3 - t4)) / 2)
                            while (samples.size > 30) samples.removeFirst()
                            offsetNs.set(samples.minByOrNull { it.first }!!.second)
                            if (!synced) Log.i(TAG, "clock synced, rtt ${rtt / 1e6} ms")
                            synced = true
                        }
                    }
                    5 -> player.configure(p.int, p.short.toInt() and 0xffff) // Configure rate, channels
                    6 -> { // Audio: i64 play_at (server ns) + f32 samples
                        val playAt = p.long
                        val floats = FloatArray(p.remaining() / 4)
                        p.asFloatBuffer().get(floats)
                        if (synced) player.enqueue(playAt, floats)
                    }
                    12 -> { // AudioS16: i64 play_at + i16 samples
                        val playAt = p.long
                        val n = p.remaining() / 2
                        val floats = FloatArray(n)
                        for (i in 0 until n) floats[i] = p.short / 32768f
                        if (synced) player.enqueue(playAt, floats)
                    }
                    13 -> { // AudioS24: i64 play_at + packed 24-bit samples
                        val playAt = p.long
                        val n = p.remaining() / 3
                        val floats = FloatArray(n)
                        for (i in 0 until n) {
                            val v = (p.get().toInt() and 0xff) or ((p.get().toInt() and 0xff) shl 8) or (p.get().toInt() shl 16)
                            floats[i] = v / 8_388_608f
                        }
                        if (synced) player.enqueue(playAt, floats)
                    }
                    14 -> { // AudioFlac: i64 play_at + FLAC frames
                        val playAt = p.long
                        val floats = try {
                            FlacDecoder.decode(p.array(), p.arrayOffset() + p.position(), p.arrayOffset() + p.limit())
                        } catch (e: FlacDecoder.FlacException) {
                            Log.w(TAG, "skipping undecodable audio: ${e.message}")
                            null
                        }
                        if (floats != null && synced) player.enqueue(playAt, floats)
                    }
                    7 -> player.flush()
                    8 -> {} // ping
                    9 -> if (capture) onCaptureStart(p.int, p.short.toInt() and 0xffff) // CaptureStart
                    10 -> onCaptureStop() // CaptureStop
                    else -> {}
                }
            }
        } finally {
            out = null
            runCatching { s.close() }
            pinger.interrupt()
            socket = null
            onCaptureStop() // the server forgets the capture with the connection
        }
    }

    companion object {
        private const val TAG = "HearthEndpoint"
        private const val MAX_FRAME = 16 shl 20
        /** Ask the server to resample anything above this: plenty for a phone, light on Wi-Fi. */
        const val MAX_RATE = 48_000
        private const val BuildConfigVersion = "android-0.3"

        private fun le(n: Int): ByteBuffer = ByteBuffer.allocate(n).order(ByteOrder.LITTLE_ENDIAN)

        fun writeFrame(out: OutputStream, type: Int, payload: ByteArray) {
            val head = le(5).putInt(payload.size + 1).put(type.toByte()).array()
            out.write(head)
            out.write(payload)
            out.flush()
        }
    }
}
