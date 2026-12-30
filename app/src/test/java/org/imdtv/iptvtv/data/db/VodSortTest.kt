package org.imdtv.iptvtv.data.db

import kotlinx.coroutines.test.runTest
import org.imdtv.iptvtv.data.model.Kind
import org.imdtv.iptvtv.data.source.addedMs
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class VodSortTest {
    private lateinit var db: AppDatabase
    @Before fun setUp() { db = inMemoryDb() }
    @After fun tearDown() { db.close() }

    @Test fun playlistAlphabeticalAndRecentlyAdded() = runTest {
        val p = db.insertTestProvider()
        db.categoryDao().upsert(listOf(CategoryEntity(providerId = p, kind = Kind.MOVIE, remoteId = "1", name = "Films")))
        val cat = db.categoryDao().allKinds(p).single().id
        fun m(name: String, added: Long) = MovieEntity(providerId = p, categoryId = cat, remoteId = name, name = name, poster = null, year = null, rating = null, streamUrl = null, addedAt = added)
        db.movieDao().upsert(listOf(m("B", 10), m("C", 30), m("A", 20))) // playlist order B, C, A
        suspend fun names(sort: String) = db.movieDao().inCategory(cat, 10, sort).map { it.name }
        assertEquals(listOf("B", "C", "A"), names("PLAYLIST"))
        assertEquals(listOf("A", "B", "C"), names("AZ"))
        assertEquals(listOf("C", "A", "B"), names("ADDED"))
    }

    @Test fun allAsOneListMixesTheGivenCategoriesOnly() = runTest {
        val p = db.insertTestProvider()
        db.categoryDao().upsert(listOf("1", "2", "3").map { CategoryEntity(providerId = p, kind = Kind.MOVIE, remoteId = it, name = "C$it") })
        val (a, b, hidden) = db.categoryDao().allKinds(p).sortedBy { it.remoteId }.map { it.id }
        fun m(name: String, cat: Long, added: Long) = MovieEntity(providerId = p, categoryId = cat, remoteId = name, name = name, poster = null, year = null, rating = null, streamUrl = null, addedAt = added)
        db.movieDao().upsert(listOf(m("Old", a, 10), m("New", b, 30), m("Mid", a, 20), m("Secret", hidden, 40)))
        assertEquals(listOf("New", "Mid", "Old"), db.movieDao().inCategories(listOf(a, b), 10, "ADDED").map { it.name })
        db.categoryDao().setHidden(hidden, true)
        val q = db.insertTestProvider()
        db.categoryDao().upsert(listOf(CategoryEntity(providerId = q, kind = Kind.MOVIE, remoteId = "9", name = "C9")))
        db.movieDao().upsert(listOf(m("Theirs", db.categoryDao().allKinds(q).single().id, 25).copy(providerId = q)))
        assertEquals(listOf("New", "Theirs", "Mid", "Old"), db.movieDao().shownIn(listOf(p, q), 10, "ADDED").map { it.name })
    }

    @Test fun titlesOfALibraryBiggerThanAPage() = runTest {
        val p = db.insertTestProvider(); val other = db.insertTestProvider()
        fun cat(id: String, provider: Long, hidden: Boolean) = CategoryEntity(providerId = provider, kind = Kind.MOVIE, remoteId = id, name = id, hidden = hidden)
        db.categoryDao().upsert(listOf(cat("1", p, false), cat("2", p, true), cat("3", other, false)))
        val (shown, hidden) = db.categoryDao().allKinds(p).sortedBy { it.remoteId }.map { it.id }
        val theirs = db.categoryDao().allKinds(other).single().id
        db.movieDao().upsert((1..17_000).map { i -> MovieEntity(providerId = if (i % 10 == 1) other else p, categoryId = if (i % 10 == 1) theirs else if (i % 10 == 0) hidden else shown,
            remoteId = "$i", name = "$i", poster = null, year = null, rating = null, streamUrl = null, addedAt = (i * 7919L) % 17_001) })
        val want = (1..17_000).filter { it % 10 > 1 }.sortedByDescending { (it * 7919L) % 17_001 }.map { "$it" }
        assertEquals(want, db.movieDao().titles(listOf(p)).map { it.name })
        assertEquals(1_700, db.movieDao().titles(listOf(other)).size)
        assertEquals(want.size + 1_700, db.movieDao().titles(listOf(p, other)).size)
    }

    @Test fun stalkerAddedDates() {
        assertEquals(1714588200000L, addedMs("2024-05-01 18:30:00"))
        assertNull(addedMs(null)); assertNull(addedMs("0000-00-00 00:00:00"))
    }
}
