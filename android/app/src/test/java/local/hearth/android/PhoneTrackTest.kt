package local.hearth.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PhoneTrackTest {
    private val sizes = mapOf(0 to 30L, 1 to 30L, 2 to 30L, 3 to 30L, 4 to 30L)

    @Test fun readAheadTakesThePlayingTrackThenTheNextOnes() {
        val pick = Readahead.pick(listOf(0, 1, 2, 3, 4), 3, { sizes[it]!! }, { false }, 1000)
        assertEquals(listOf(0, 1, 2, 3), pick)
    }

    @Test fun readAheadSkipsWhatIsOnThePhone() {
        // 0 is playing and cached, 2 is downloaded: count still ends at the third next track
        val pick = Readahead.pick(listOf(0, 1, 2, 3, 4), 3, { sizes[it]!! }, { it == 0 || it == 2 }, 1000)
        assertEquals(listOf(1, 3), pick)
    }

    @Test fun readAheadKeepsToTheBudgetButAlwaysThePlayingTrack() {
        val pick = Readahead.pick(listOf(2, 3, 4), 5, { 100L }, { false }, 150)
        assertEquals(listOf(2), pick)
        assertEquals(listOf(2, 3), Readahead.pick(listOf(2, 3, 4), 5, { 100L }, { false }, 250))
    }

    @Test fun readAheadFollowsThePlayOrder() {
        assertEquals(listOf(4, 1, 3), Readahead.pick(listOf(4, 1, 3, 0), 2, { 1L }, { false }, 1000))
        assertEquals(listOf(4), Readahead.pick(listOf(4, 1, 3), 0, { 1L }, { false }, 1000))
    }

    @Test fun parsesTheServersTracks() {
        val json = """[{"id":7,"title":"Song","artist":"A","album":"B","album_id":3,"track_no":2,"disc_no":1,"duration_ms":180000,"size":1234,"version":"4d2-65f0","mime":"audio/flac","file":"/api/tracks/7/file"},{"id":0},{"title":"no id"}]"""
        val list = PhoneTrack.parseList(json)
        assertEquals(1, list.size)
        val t = list[0]
        assertEquals("t7-4d2-65f0", t.cacheKey)
        assertEquals("7-4d2-65f0.flac", t.fileName)
        assertEquals(t, PhoneTrack.parse(t.toJson()))
        assertEquals(emptyList<PhoneTrack>(), PhoneTrack.parseList("not json"))
    }

    @Test fun offlineItemsFromTheResolveAnswer() {
        val r = JSONObject("""{"albums":[{"id":3,"title":"B","artist":"A","tracks":[{"id":7,"title":"Song","album_id":3,"size":1,"version":"v"}]}],"playlists":[{"id":9,"name":"Mix","tracks":[{"id":8,"title":"X","album_id":5,"size":1,"version":"v"}]}],"tracks":[]}""")
        val items = OfflineItem.fromResolve(r, 100)
        assertEquals(listOf("album:3", "playlist:9"), items.map { it.key })
        assertEquals("A", items[0].subtitle)
        assertEquals(5L, items[1].coverAlbum)
        assertEquals(items[1], OfflineItem.parse(items[1].toJson()))
        assertNull(OfflineItem.parse(JSONObject("""{"kind":"other"}""")))
    }
}
