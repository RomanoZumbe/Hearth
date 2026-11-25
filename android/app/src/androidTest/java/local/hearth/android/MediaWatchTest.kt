package local.hearth.android

import android.graphics.Bitmap
import android.graphics.Color
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/**
 * On the emulator only: a media session created here plays "Test Song"; [MediaWatch] follows it
 * and produces Hearth's InputMeta JSON. Silent: the session only carries metadata and a state.
 */
@RunWith(AndroidJUnit4::class)
class MediaWatchTest {
    private val inst = InstrumentationRegistry.getInstrumentation()
    private val ctx = inst.targetContext
    private val sent = LinkedBlockingQueue<String>()
    private lateinit var session: MediaSession
    private lateinit var watch: MediaWatch

    private fun shell(cmd: String) = inst.uiAutomation.executeShellCommand(cmd).close()

    private fun next(pred: (String) -> Boolean): String {
        val end = SystemClock.elapsedRealtime() + 10_000
        while (SystemClock.elapsedRealtime() < end) {
            val m = sent.poll(500, TimeUnit.MILLISECONDS) ?: continue
            if (pred(m)) return m
        }
        throw AssertionError("nothing matching arrived; queue: $sent")
    }

    private fun play(title: String, state: Int, cover: Boolean) {
        val md = MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_TITLE, title)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, "Test Artist")
            .putString(MediaMetadata.METADATA_KEY_ALBUM, "Test Album")
            .putLong(MediaMetadata.METADATA_KEY_DURATION, 180_000)
        if (cover) md.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, Bitmap.createBitmap(800, 800, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.rgb(200, 80, 30)) })
        session.setMetadata(md.build())
        session.setPlaybackState(PlaybackState.Builder().setState(state, 30_000, 1f).setActions(PlaybackState.ACTION_PLAY_PAUSE).build())
    }

    @Before
    fun setUp() {
        shell("cmd notification allow_listener ${ctx.packageName}/${NowPlayingListener::class.java.name}")
        SystemClock.sleep(1000)
        inst.runOnMainSync {
            session = MediaSession(ctx, "hearth-test").apply { isActive = true }
        }
        play("Test Song", PlaybackState.STATE_PLAYING, cover = true)
        watch = MediaWatch(ctx, { sent.add(it) }, skipPackage = null)
        watch.start()
    }

    @After
    fun tearDown() {
        watch.stop()
        inst.runOnMainSync { session.release() }
        shell("cmd notification disallow_listener ${ctx.packageName}/${NowPlayingListener::class.java.name}")
    }

    @Test
    fun followsTheSession() {
        assertTrue("notification access granted for the test", MediaWatch.allowed(ctx))
        val first = next { it.contains("\"Test Song\"") }
        assertTrue(first, first.contains("\"artist\":\"Test Artist\"") && first.contains("\"album\":\"Test Album\"") && first.contains("\"duration_ms\":180000"))
        assertTrue(first, first.contains("\"playing\":true") && first.contains("\"source\":\"android\"") && first.contains("\"dev\":\"capture\""))
        val pos = Regex("\"position_ms\":(\\d+)").find(first)?.groupValues?.get(1)?.toLong()
        assertNotNull(first, pos)
        assertTrue("position near 30 s: $pos", pos!! in 30_000..40_000)
        val art = Regex("\"art\":\"([^\"]+)\"").find(first)?.groupValues?.get(1)
        assertNotNull("the cover came along", art)
        val jpeg = android.util.Base64.decode(art, android.util.Base64.DEFAULT)
        val bmp = android.graphics.BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size)
        assertEquals("scaled to 512 px", 512, maxOf(bmp.width, bmp.height))

        play("Second Song", PlaybackState.STATE_PLAYING, cover = false)
        val second = next { it.contains("\"Second Song\"") }
        assertTrue(second, !second.contains("\"art\""))

        play("Second Song", PlaybackState.STATE_PAUSED, cover = false)
        next { it.contains("\"Second Song\"") && it.contains("\"playing\":false") }

        inst.runOnMainSync { session.isActive = false; session.release() }
        next { it == MediaInfo.CLEAR }
        inst.runOnMainSync { session = MediaSession(ctx, "hearth-test-2") } // for tearDown
    }
}
