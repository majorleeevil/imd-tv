package org.imdtv.iptvtv.ui.settings

import org.imdtv.iptvtv.data.db.CategoryEntity
import org.imdtv.iptvtv.data.model.Kind
import org.junit.Assert.assertEquals
import org.junit.Test

class LanguageRowsTest {
    private fun cat(kind: Kind, country: String?, hidden: Boolean) = CategoryEntity(providerId = 1, kind = kind, remoteId = "$kind$country$hidden", name = "n", country = country, hidden = hidden)
    private fun rows(vararg c: CategoryEntity) = languageRows(c.toList()).flatMap { l -> l.countries.filter { !it.idle }.map { it.country to it.shown } }

    @Test fun otherGoesByLiveCategories() {
        assertEquals("films still showing: Other can be switched on again", listOf(null to false), rows(cat(Kind.LIVE, null, true), cat(Kind.MOVIE, null, false)))
        assertEquals(listOf(null to true), rows(cat(Kind.LIVE, null, false), cat(Kind.MOVIE, null, true)))
    }

    @Test fun otherWithFilmsOnly() {
        assertEquals("nothing it could hide", listOf("GB" to true), rows(cat(Kind.LIVE, "GB", false), cat(Kind.MOVIE, null, false)))
        assertEquals("one hidden by hand", listOf("GB" to true), rows(cat(Kind.LIVE, "GB", false), cat(Kind.MOVIE, null, false), cat(Kind.SERIES, null, true)))
        assertEquals("hidden by an older version: the way back", listOf("GB" to true, null to false), rows(cat(Kind.LIVE, "GB", false), cat(Kind.MOVIE, null, true)))
    }

    @Test fun theTvsLanguageFirstThenByItsNameOtherLast() {
        val cats = listOf(cat(Kind.LIVE, null, false), cat(Kind.LIVE, "DE", false), cat(Kind.LIVE, "FR", true), cat(Kind.LIVE, "GB", false), cat(Kind.MOVIE, "GB", true))
        val rows = languageRows(cats, "French") { if (it == "German") "Allemand" else if (it == "English") "Anglais" else it }
        assertEquals(listOf("French", "German", "English", "Other"), rows.map { it.language })
        assertEquals(listOf(2 to true), rows[2].countries.map { it.categories to it.partly })
    }

    @Test fun aLanguageWithoutACountryIsOneRow() {
        val rows = languageRows(listOf(cat(Kind.LIVE, "SA", false), cat(Kind.LIVE, "script:Arab", true), cat(Kind.LIVE, "LB", false)))
        assertEquals(listOf(listOf("LB"), listOf("SA", "script:Arab")), rows.single().countries.map { it.codes }.sortedBy { it.size })
    }

    @Test fun aCountryGoesByEveryKind() = assertEquals(listOf("GB" to true), rows(cat(Kind.LIVE, "GB", true), cat(Kind.MOVIE, "GB", false)))
}
