package org.imdtv.iptvtv.data.repo

import org.junit.Assert.assertEquals
import org.junit.Test

class NameGuideTest {
    @Test fun byHandTakesThePartAfterTheSeparatorOrTheWholeName() {
        assertEquals("Sky Sports Main Event", nameGuideTitle("UK: Sky Sports Main Event"))
        assertEquals("EPL 04", nameGuideTitle("EPL 04"))
        assertEquals("ESPN+ 07:", nameGuideTitle("ESPN+ 07:"))
    }
}
