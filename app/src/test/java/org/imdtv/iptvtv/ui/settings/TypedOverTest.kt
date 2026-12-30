package org.imdtv.iptvtv.ui.settings

import org.junit.Assert.assertEquals
import org.junit.Test

class TypedOverTest {
    @Test fun aWholeAddressAfterThePrefixReplacesIt() {
        assertEquals("https://tv.example:8096", typedOver("http://", "http://https://tv.example:8096"))
        assertEquals("http://10.0.0.2:8096", typedOver("http://", "http://10.0.0.2:8096"))
        assertEquals("https://a", typedOver("http://", "https://a"))
        assertEquals("http://b://c", typedOver("http://old", "http://b://c")) // an address already saved is left as typed
    }
}
