package de.romanozumbe.homenet

import android.util.Base64
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import okhttp3.Request
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.IOException
import java.util.concurrent.TimeUnit

/**
 * The real tunnel on an emulator against a local userspace WireGuard peer
 * (`go run ./cmd/testpeer -blob 9000 -conf peer.conf`, emulator reaches the host as 10.0.2.2):
 *
 *     ./gradlew :homenet:connectedDebugAndroidTest \
 *       -Pandroid.testInstrumentationRunnerArguments.conf=$(base64 -w0 peer.conf) \
 *       -Pandroid.testInstrumentationRunnerArguments.server=10.99.0.1:9000
 *
 * Skipped without the arguments. The configuration holds a throwaway key made by the test peer.
 */
@RunWith(AndroidJUnit4::class)
class TunnelOnDeviceTest {
    private val args = InstrumentationRegistry.getArguments()

    @Test
    fun autoModeFallsBackToTunnelAndStreams() = runBlocking {
        val confB64 = args.getString("conf")
        val server = args.getString("server")
        assumeTrue("no test peer configured", confB64 != null && server != null)
        val cfg = WgConfig.parse(String(Base64.decode(confB64, Base64.DEFAULT)))
        val host = server!!.substringBefore(':')
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        lateinit var net: HomeNet
        val base = OkHttpClient.Builder().retryOnConnectionFailure(false).build()
        val probe = Probe { router, timeoutMs ->
            val c = net.client(base, router).newBuilder().callTimeout(timeoutMs, TimeUnit.MILLISECONDS).build()
            withContext(Dispatchers.IO) {
                try {
                    c.newCall(Request.Builder().url("http://$server/api/v1/info").build()).execute().use { r ->
                        when {
                            !r.isSuccessful -> ProbeResult.UNREACHABLE
                            r.body!!.string().contains("test-peer-server") -> ProbeResult.OK
                            else -> ProbeResult.WRONG_SERVER
                        }
                    }
                } catch (e: IOException) {
                    Log.i(TAG, "probe failed: $e caused by ${e.cause} ${e.cause?.cause}")
                    ProbeResult.UNREACHABLE
                }
            }
        }
        net = HomeNet(scope, GoTunnelEngine, probe, MutableStateFlow(NetworkState(NetworkKind.WIFI, 1)), log = { Log.i(TAG, it) })
        net.setServerHosts(listOf(host))
        net.setConfig(cfg)
        val t0 = System.nanoTime()
        net.start()
        val st = withTimeout(30_000) { net.status.first { it.route != Route.CHECKING } }
        val decideMs = (System.nanoTime() - t0) / 1_000_000
        Log.i(TAG, "route ${st.route} after $decideMs ms (${st.detail})")
        assertEquals(Route.TUNNEL, st.route)

        val client = net.install(OkHttpClient.Builder()).readTimeout(30, TimeUnit.SECONDS).build()
        val mb = 64
        val start = System.nanoTime()
        val n = withContext(Dispatchers.IO) {
            client.newCall(Request.Builder().url("http://$server/blob?mb=$mb").build()).execute().use { r ->
                assertTrue(r.isSuccessful)
                r.body!!.source().let { src ->
                    var total = 0L
                    val buf = okio.Buffer()
                    while (true) {
                        val read = src.read(buf, 256 * 1024)
                        if (read < 0) break
                        total += read
                        buf.clear()
                    }
                    total
                }
            }
        }
        val secs = (System.nanoTime() - start) / 1e9
        val mbit = n * 8 / secs / 1e6
        Log.i(TAG, "throughput: $n bytes in %.2f s = %.0f Mbit/s".format(secs, mbit))
        println("HOMENET_THROUGHPUT_MBIT=%.0f DECIDE_MS=$decideMs".format(mbit))
        assertEquals(mb.toLong() shl 20, n)
        net.refreshStats()
        assertTrue(net.status.value.lastHandshake > 0)
        net.stop()
        scope.cancel()
    }

    companion object {
        private const val TAG = "HomeNetTest"
    }
}
