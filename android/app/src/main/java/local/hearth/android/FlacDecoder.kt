package local.hearth.android

/**
 * Decoder for the FLAC frames the Hearth server sends (HEP message 14, see the server's
 * flac.rs): CONSTANT, VERBATIM and FIXED subframes, Rice residuals, wasted bits and stereo
 * decorrelation. LPC subframes aren't produced by Hearth and are rejected.
 */
object FlacDecoder {
    class FlacException(msg: String) : Exception(msg)

    private class Bits(val b: ByteArray, val start: Int, val end: Int) {
        var pos = start * 8L

        fun get(n: Int): Int {
            if (pos + n > end * 8L) throw FlacException("truncated frame")
            var v = 0
            for (i in 0 until n) {
                val byte = b[(pos ushr 3).toInt()].toInt()
                v = (v shl 1) or ((byte ushr (7 - (pos and 7).toInt())) and 1)
                pos++
            }
            return v
        }

        fun signed(n: Int): Int {
            if (n == 0) return 0
            val v = get(n)
            return (v shl (32 - n)) shr (32 - n)
        }

        fun unary(): Int {
            var n = 0
            while (get(1) == 0) n++
            return n
        }

        fun align() { pos = (pos + 7) and 7L.inv() }
    }

    private fun crc8(b: ByteArray, from: Int, to: Int): Int {
        var c = 0
        for (i in from until to) {
            c = c xor (b[i].toInt() and 0xff)
            repeat(8) { c = if (c and 0x80 != 0) ((c shl 1) xor 0x07) and 0xff else (c shl 1) and 0xff }
        }
        return c
    }

    private fun crc16(b: ByteArray, from: Int, to: Int): Int {
        var c = 0
        for (i in from until to) {
            c = c xor ((b[i].toInt() and 0xff) shl 8)
            repeat(8) { c = if (c and 0x8000 != 0) ((c shl 1) xor 0x8005) and 0xffff else (c shl 1) and 0xffff }
        }
        return c
    }

    /** Decode concatenated frames in b[from, to) to interleaved floats. */
    fun decode(b: ByteArray, from: Int = 0, to: Int = b.size): FloatArray {
        val parts = ArrayList<FloatArray>()
        var at = from
        while (at < to) {
            val (samples, used) = frame(b, at, to)
            parts += samples
            at += used
        }
        if (parts.size == 1) return parts[0]
        val out = FloatArray(parts.sumOf { it.size })
        var i = 0
        for (p in parts) { p.copyInto(out, i); i += p.size }
        return out
    }

    private fun frame(b: ByteArray, start: Int, end: Int): Pair<FloatArray, Int> {
        val r = Bits(b, start, end)
        if (r.get(15) != 0b111111111111100) throw FlacException("no frame sync")
        r.get(1)
        val bsCode = r.get(4)
        val rateCode = r.get(4)
        val assignment = r.get(4)
        val bps = when (r.get(3)) { 1 -> 8; 2 -> 12; 4 -> 16; 5 -> 20; 6 -> 24; else -> throw FlacException("sample size") }
        r.get(1)
        val first = r.get(8)
        var extra = Integer.numberOfLeadingZeros(first.inv() shl 24).coerceAtLeast(1) - 1
        while (extra-- > 0) r.get(8)
        val block = when (bsCode) {
            1 -> 192
            in 2..5 -> 576 shl (bsCode - 2)
            6 -> r.get(8) + 1
            7 -> r.get(16) + 1
            in 8..15 -> 256 shl (bsCode - 8)
            else -> throw FlacException("block size")
        }
        when (rateCode) { 12 -> r.get(8); 13, 14 -> r.get(16); 15 -> throw FlacException("rate") }
        val headerEnd = (r.pos / 8).toInt()
        if (r.get(8) != crc8(b, start, headerEnd)) throw FlacException("header CRC")
        val channels = when (assignment) { in 0..7 -> assignment + 1; in 8..10 -> 2; else -> throw FlacException("channels") }
        val ch = Array(channels) { c ->
            val side = (assignment == 8 && c == 1) || (assignment == 9 && c == 0) || (assignment == 10 && c == 1)
            subframe(r, block, bps + if (side) 1 else 0)
        }
        r.align()
        val frameEnd = (r.pos / 8).toInt()
        if (frameEnd + 2 > end) throw FlacException("truncated frame")
        val crc = ((b[frameEnd].toInt() and 0xff) shl 8) or (b[frameEnd + 1].toInt() and 0xff)
        if (crc != crc16(b, start, frameEnd)) throw FlacException("frame CRC")
        when (assignment) {
            8 -> for (i in 0 until block) ch[1][i] = ch[0][i] - ch[1][i]
            9 -> for (i in 0 until block) ch[0][i] += ch[1][i]
            10 -> for (i in 0 until block) {
                val side = ch[1][i]
                val mid = (ch[0][i] shl 1) or (side and 1)
                ch[0][i] = (mid + side) shr 1
                ch[1][i] = (mid - side) shr 1
            }
        }
        val scale = 1f / (1 shl (bps - 1))
        val out = FloatArray(block * channels)
        var k = 0
        for (i in 0 until block) for (c in 0 until channels) out[k++] = ch[c][i] * scale
        return out to (frameEnd + 2 - start)
    }

    private fun subframe(r: Bits, block: Int, bpsIn: Int): IntArray {
        if (r.get(1) != 0) throw FlacException("subframe padding")
        val type = r.get(6)
        val wasted = if (r.get(1) == 1) r.unary() + 1 else 0
        val bps = bpsIn - wasted
        val x = IntArray(block)
        when (type) {
            0 -> x.fill(r.signed(bps))
            1 -> for (i in 0 until block) x[i] = r.signed(bps)
            in 8..12 -> {
                val order = type - 8
                for (i in 0 until order) x[i] = r.signed(bps)
                val method = r.get(2)
                if (method > 1) throw FlacException("residual coding")
                val pbits = if (method == 0) 4 else 5
                val escape = if (method == 0) 15 else 31
                val p = r.get(4)
                val len = block shr p
                var i = order
                for (part in 0 until (1 shl p)) {
                    val n = if (part == 0) len - order else len
                    val k = r.get(pbits)
                    if (k == escape) {
                        val raw = r.get(5)
                        repeat(n) { x[i++] = r.signed(raw) }
                    } else {
                        repeat(n) {
                            val u = (r.unary() shl k) or r.get(k)
                            x[i++] = (u ushr 1) xor -(u and 1)
                        }
                    }
                }
                for (j in order until block) {
                    x[j] += when (order) {
                        0 -> 0
                        1 -> x[j - 1]
                        2 -> 2 * x[j - 1] - x[j - 2]
                        3 -> 3 * x[j - 1] - 3 * x[j - 2] + x[j - 3]
                        else -> 4 * x[j - 1] - 6 * x[j - 2] + 4 * x[j - 3] - x[j - 4]
                    }
                }
            }
            else -> throw FlacException("unsupported subframe type $type")
        }
        if (wasted > 0) for (i in 0 until block) x[i] = x[i] shl wasted
        return x
    }
}
