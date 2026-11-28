package local.hearth.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class UpNextTest {
    private fun entry(uid: Long, by: Long) = QueueEntry(uid, "Song $uid", "Band", "Album", 1, 1000, null, null, uid = uid, addedBy = by)

    private fun zone(id: String, state: String, index: Int, vararg q: QueueEntry) =
        ZoneState(id, "Zone $id", state, index, 0, 0, q.toList(), 20, false, listOf("o-$id"), null, null)

    @Test
    fun tellsOncePerItemOnlyForTheUser() {
        val told = HashSet<Long>()
        val kitchen = zone("k", "playing", 0, entry(1, 2), entry(2, 7), entry(3, 7))
        val due = UpNext.due(listOf(kitchen), 7, told)
        assertEquals(listOf(2L), due.map { it.second.uid })
        assertTrue("told only once", UpNext.due(listOf(kitchen), 7, told).isEmpty())
        val moved = zone("k", "playing", 1, entry(1, 2), entry(2, 7), entry(3, 7))
        assertEquals("then the one after", listOf(3L), UpNext.due(listOf(moved), 7, told).map { it.second.uid })
    }

    @Test
    fun notWhileStoppedNorForGuestsNorOthers() {
        val stopped = zone("k", "stopped", 0, entry(1, 2), entry(2, 7))
        assertTrue(UpNext.due(listOf(stopped), 7, HashSet()).isEmpty())
        val playing = zone("k", "playing", 0, entry(1, 2), entry(2, 7))
        assertTrue("a guest (0) gets none", UpNext.due(listOf(playing), 0, HashSet()).isEmpty())
        assertTrue("someone else's", UpNext.due(listOf(playing), 3, HashSet()).isEmpty())
        val last = zone("k", "playing", 1, entry(1, 2), entry(2, 7))
        assertTrue("nothing after the last", UpNext.due(listOf(last), 7, HashSet()).isEmpty())
    }

    @Test
    fun onlyInASharedZone() {
        val mine = zone("k", "playing", 0, entry(1, 7), entry(2, 7))
        assertTrue("my own zone, all mine: nothing to say", UpNext.due(listOf(mine), 7, HashSet()).isEmpty())
        val party = mine.copy(party = true)
        assertEquals("party mode on", listOf(2L), UpNext.due(listOf(party), 7, HashSet()).map { it.second.uid })
        val company = mine.copy(listeners = listOf(7, 3))
        assertEquals("someone else listening", listOf(2L), UpNext.due(listOf(company), 7, HashSet()).map { it.second.uid })
        val alone = mine.copy(listeners = listOf(7))
        assertTrue("only me listening", UpNext.due(listOf(alone), 7, HashSet()).isEmpty())
    }
}
