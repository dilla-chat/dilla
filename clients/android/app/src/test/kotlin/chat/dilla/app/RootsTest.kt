package chat.dilla.app

import org.junit.Assert.assertEquals
import org.junit.Test

class RootsTest {
    @Test fun onlyTheSystemsRootsAreTrusted() {
        val store = mapOf("system:a1" to byteArrayOf(1), "user:b2" to byteArrayOf(2), "system:c3" to byteArrayOf(3), "system:gone" to null)
        val roots = rootsOf(store.keys.toList()) { store[it] }
        assertEquals(listOf(listOf<Byte>(1), listOf<Byte>(3)), roots.map { it.toList() })
    }
}
