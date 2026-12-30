package org.imdtv.iptvtv.ui

import org.imdtv.iptvtv.data.settings.AppSettings
import org.junit.Assert.assertEquals
import org.junit.Test

class HeldBackTest {
    private val usual = AppSettings()
    private val anywhere = AppSettings(holdBackToPlaying = true)
    private fun held(s: AppSettings, top: Screen, inGuide: Boolean = false, menu: Boolean = false, catchUp: Boolean = false, playing: Boolean = false, last: Boolean = false) =
        heldBack(s, top, inGuide, onGuide = top == Screen.Live, menu, catchUp, playing, last)

    @Test fun inTheGuide() {
        assertEquals(HeldBack.FULL, held(usual, Screen.Live, inGuide = true, playing = true))
        assertEquals(HeldBack.MENU, held(usual.copy(backToFullScreen = true), Screen.Live, inGuide = true, playing = true))
        assertEquals(null, held(usual.copy(holdBackOther = false), Screen.Live, inGuide = true, playing = true))
        assertEquals(HeldBack.CATCH_UP, held(usual, Screen.Live, catchUp = true))
    }
    // #298: from the top menu, whatever a tap of Back does.
    @Test fun fromTheTopMenu() {
        listOf(usual, usual.copy(backToFullScreen = true), anywhere, anywhere.copy(holdBackOther = false)).forEach {
            assertEquals(HeldBack.FULL, held(it, Screen.Live, inGuide = true, menu = true, playing = true)) }
    }
    @Test fun elsewhere() {
        assertEquals(null, held(usual, Screen.Recordings, playing = true))
        assertEquals(HeldBack.FULL, held(anywhere, Screen.Vod, menu = true, playing = true))
        assertEquals(HeldBack.LAST, held(anywhere, Screen.Recordings, last = true))
        assertEquals(null, held(anywhere, Screen.Recordings))
        listOf(Screen.Player("x", live = false), Screen.MultiWatch, Screen.Setup()).forEach { assertEquals(null, held(anywhere, it, playing = true, last = true)) }
    }
}
