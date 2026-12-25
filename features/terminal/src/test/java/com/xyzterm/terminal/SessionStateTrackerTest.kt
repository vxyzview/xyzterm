package com.xyzterm.terminal

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionStateTrackerTest {
    @Test
    fun `starting, failing and succeeding are reflected in state`() {
        val tracker = SessionStateTracker()
        assertEquals(SessionState.DORMANT, tracker.state("main", isLive = false))
        assertNull(tracker.error("main"))

        tracker.markStarting("main")
        assertEquals(SessionState.STARTING, tracker.state("main", isLive = false))
        assertTrue("main" !in tracker.sessionList)

        tracker.markFailed("main", "boom")
        assertEquals(SessionState.FAILED, tracker.state("main", isLive = false))
        assertEquals("boom", tracker.error("main"))

        tracker.markStarting("main")
        assertNull("a new attempt clears the previous error", tracker.error("main"))
        assertEquals(SessionState.STARTING, tracker.state("main", isLive = false))

        tracker.markLive("main")
        assertEquals(SessionState.LIVE, tracker.state("main", isLive = true))
        assertEquals(listOf("main"), tracker.sessionList.toList())
        assertNull(tracker.error("main"))
    }

    @Test
    fun `listing is idempotent and live state wins over a stale starting mark`() {
        val tracker = SessionStateTracker()
        tracker.ensureListed("main")
        tracker.ensureListed("main")
        assertEquals(listOf("main"), tracker.sessionList.toList())

        tracker.markStarting("main")
        assertEquals(SessionState.LIVE, tracker.state("main", isLive = true))
    }

    @Test
    fun `rename moves the list entry and transient state`() {
        val tracker = SessionStateTracker()
        tracker.markStarting("old")
        tracker.markFailed("old", "failed to start")
        tracker.sessionList.add("old")

        tracker.rename("old", "new")

        assertEquals(listOf("new"), tracker.sessionList.toList())
        assertEquals("failed to start", tracker.error("new"))
        assertNull(tracker.error("old"))
        assertEquals(SessionState.FAILED, tracker.state("new", isLive = false))
    }

    @Test
    fun `remove clears list, starting and error state`() {
        val tracker = SessionStateTracker()
        tracker.sessionList.add("main")
        tracker.markStarting("main")
        tracker.markFailed("main", "boom")

        tracker.remove("main")

        assertTrue(tracker.sessionList.isEmpty())
        assertNull(tracker.error("main"))
        assertEquals(SessionState.DORMANT, tracker.state("main", isLive = false))
    }

    @Test
    fun `clearTransient keeps the listed sessions`() {
        val tracker = SessionStateTracker()
        tracker.sessionList.add("main")
        tracker.markFailed("main", "boom")

        tracker.clearTransient()

        assertFalse(tracker.sessionList.isEmpty())
        assertNull(tracker.error("main"))
        assertEquals(SessionState.DORMANT, tracker.state("main", isLive = false))
    }
}
