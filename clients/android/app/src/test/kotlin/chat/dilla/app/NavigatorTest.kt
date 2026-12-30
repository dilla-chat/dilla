package chat.dilla.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NavigatorTest {
    @Test fun backGoesDownAndNotPastTheFirst() {
        val nav = Navigator(Page.Start)
        nav.go(Page.Home)
        nav.go(Page.Conversation("c1"))
        assertTrue(nav.back())
        assertEquals(Page.Home, nav.top)
        assertTrue(nav.back())
        assertFalse(nav.back())
        assertEquals(listOf(Page.Start), nav.stack.value)
        nav.go(Page.Dms)
        nav.reset(Page.Home)
        assertEquals(listOf(Page.Home), nav.stack.value)
    }

    @Test fun onlyThePagesOfTheClientNeedIt() {
        val flow = FakeFlow()
        assertEquals(listOf(true, true, true), listOf(Page.Home, Page.Dms, Page.Conversation("c1")).map { it.needsClient })
        assertEquals(listOf(false, false, false, false), listOf(Page.Start, Page.SignIn(flow, "a"), Page.Code(flow, "a", "h"), Page.AddDevice(flow, "a", "h", null)).map { it.needsClient })
    }
}
