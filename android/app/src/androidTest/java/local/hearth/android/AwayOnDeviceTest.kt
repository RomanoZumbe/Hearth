package local.hearth.android

import android.util.Base64
import androidx.media3.common.util.UnstableApi
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import de.romanozumbe.homenet.Route
import okhttp3.Request
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Access from away on the emulator, against tests/fakes/fake_hearth_android.py and the WireGuard
 * test peer (android/README.md, "Testing access from away"): sets the app up for the fake
 * (server, own player, the peer's throwaway configuration imported into the app's real store),
 * waits for the route the caller expects and loads /api/status through the app's own client.
 * The app keeps this setup afterwards, so the app itself can be tried next. Skipped without
 * arguments.
 *
 *     adb -s emulator-5592 shell am instrument -w -e conf "$(base64 -w0 peer.conf)" \
 *         -e server http://10.0.2.2:28930 -e route DIRECT \
 *         -e class local.hearth.android.AwayOnDeviceTest local.hearth.android.test/androidx.test.runner.AndroidJUnitRunner
 */
@UnstableApi
@RunWith(AndroidJUnit4::class)
class AwayOnDeviceTest {
    private val args = InstrumentationRegistry.getArguments()
    private val ctx = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun setUpAndReachTheServer() {
        val conf = args.getString("conf")
        val server = args.getString("server")
        assumeTrue("no test peer configured", conf != null && server != null)
        val expected = Route.valueOf(args.getString("route") ?: "DIRECT")
        Prefs.of(ctx).edit().putString(Prefs.KEY_SERVER, server).putString("playback_mode", Prefs.MODE_PHONE).commit()
        Prefs.setServerId(ctx, null)
        val away = AwayNet.get(ctx)
        away.sync()
        assertNull(away.import(String(Base64.decode(conf, Base64.DEFAULT))))
        val end = System.currentTimeMillis() + 30_000
        while (System.currentTimeMillis() < end && away.status.value.route != expected) Thread.sleep(200)
        assertEquals(away.status.value.detail, expected, away.status.value.route)
        val body = PhoneCache.http(ctx).newCall(Request.Builder().url("$server/api/status").build()).execute().use { it.body!!.string() }
        assertTrue(body, body.contains("\"Hearth\""))
        // learned from the first answer
        val end2 = System.currentTimeMillis() + 5_000
        while (System.currentTimeMillis() < end2 && Prefs.serverId(ctx) == null) Thread.sleep(100)
        assertEquals("fake-away-1", Prefs.serverId(ctx))
        Thread.sleep(500) // preferences written before the process ends
    }
}
