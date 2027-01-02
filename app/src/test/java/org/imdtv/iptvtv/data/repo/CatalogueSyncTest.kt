package org.imdtv.iptvtv.data.repo

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.imdtv.iptvtv.data.db.AppDatabase
import org.imdtv.iptvtv.data.db.FavouriteEntity
import org.imdtv.iptvtv.data.db.HideRuleEntity
import org.imdtv.iptvtv.data.db.ProviderEntity
import org.imdtv.iptvtv.data.db.ProviderType
import org.imdtv.iptvtv.data.db.inMemoryDb
import org.imdtv.iptvtv.data.db.insertTestProvider
import org.imdtv.iptvtv.data.model.Kind
import org.imdtv.iptvtv.data.model.Movie
import org.imdtv.iptvtv.data.model.StreamFormat
import kotlin.time.Duration.Companion.hours

@RunWith(RobolectricTestRunner::class)
class CatalogueSyncTest {
    @get:Rule val tmp = TemporaryFolder()
    private lateinit var db: AppDatabase
    private lateinit var sync: CatalogueSync

    @Before fun setUp() { db = inMemoryDb(); sync = CatalogueSync(db) }
    @After fun tearDown() { db.close() }

    @Test fun stagesAreReportedInOrder() = kotlinx.coroutines.test.runTest {
        val p = db.insertTestProvider()
        val stages = ArrayList<SyncStage>()
        val src = FakeSource(liveCats = listOf(live("5", "UK")), channels = listOf(channel("a", "A"), channel("b", "B")))
        sync.sync(p, src, loads = { it != Kind.SERIES }, onStage = { stages += it })
        assertEquals(listOf(SyncStage.Connecting, SyncStage.Loading(Kind.LIVE), SyncStage.Loading(Kind.LIVE, 2, 2), SyncStage.Loaded(Kind.LIVE, 2),
            SyncStage.Loading(Kind.MOVIE), SyncStage.Loaded(Kind.MOVIE, 0), SyncStage.Loaded(Kind.SERIES, null)), stages)
    }

    /** Discord, 24-29 Dec: a big Stalker portal's films are there while the rest still loads, and stay when it breaks off. */
    @Test fun firstLoadSavesFilmsAsTheyArrive() = runTest {
        val p = db.insertTestProvider()
        fun films(r: IntRange) = r.map { Movie("m$it", "c", "Film $it", null, null, null, "http://h/$it") }
        val src = FakeSource(vodCats = listOf(org.imdtv.iptvtv.data.model.Category("c", "Films", Kind.MOVIE)))
        val counts = ArrayList<Int?>()
        val slow = object : org.imdtv.iptvtv.data.source.PlaylistSource by src {
            override suspend fun movies(arrived: suspend (List<Movie>) -> Unit): List<Movie> { arrived(films(1..600)); arrived(films(601..700)); throw java.io.IOException("cut") }
        }
        runCatching { sync.sync(p, slow, onStage = { if (it is SyncStage.Loading && it.kind == Kind.MOVIE && it.total == null) counts += it.done }) }
        assertEquals(600, db.movieDao().counts(p).sumOf { it.n })
        assertEquals(listOf(600, 700), counts.filterNotNull())
        src.movieList = films(2..3)
        sync.sync(p, src)
        assertEquals(2, db.movieDao().counts(p).sumOf { it.n }) // the whole list settles what stays
    }

    @Test fun filmsLoadedLaterKeepToTheCountriesPicked() = runTest {
        val p = db.insertTestProvider()
        fun film(id: String, name: String) = org.imdtv.iptvtv.data.model.Category(id, name, Kind.MOVIE)
        val src = FakeSource(liveCats = listOf(live("1", "FR| Sport"), live("2", "UK| News"), live("3", "Radio")), vodCats = listOf(film("4", "FR| Films"), film("5", "UK| Films"), film("6", "Action")))
        sync.sync(p, src, kinds = setOf(Kind.LIVE))
        db.categoryDao().setHiddenForCountries(p, listOf("FR"), true); db.categoryDao().setHiddenForNoCountry(p, true)
        sync.sync(p, src, kinds = setOf(Kind.MOVIE, Kind.SERIES))
        assertEquals(listOf("1", "3", "4"), db.categoryDao().allKinds(p).filter { it.hidden }.map { it.remoteId }.sorted())
    }

    @Test fun otherKindsAreLeftAlone() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("5", "UK")), channels = listOf(channel("a", "A")))
        sync.sync(p, src, kinds = setOf(Kind.LIVE))
        sync.sync(p, src, kinds = setOf(Kind.MOVIE, Kind.SERIES))
        assertEquals(1, db.channelDao().count(p))
    }

    private suspend fun liveCat(p: Long, remoteId: String) =
        db.categoryDao().byRemoteIds(p, Kind.LIVE).single { it.remoteId == remoteId }

    private suspend fun chan(p: Long, remoteId: String) =
        db.channelDao().byProvider(p).singleOrNull { it.remoteId == remoteId }

    @Test
    fun preservesUserFieldsOnRename() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("5", "UK News")))
        sync.sync(p, src)
        db.categoryDao().update(liveCat(p, "5").copy(hidden = true, sortOrder = 9))

        src.liveCats = listOf(live("5", "UK | News"))
        sync.sync(p, src)

        val c = liveCat(p, "5")
        assertEquals("UK | News", c.name)
        assertTrue(c.hidden)
        assertEquals(9, c.sortOrder)
    }

    /** #211: a moved channel stays where the user put it over syncs, goes back on request, and when its new category is gone. */
    @Test
    fun movedChannelStaysPut() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("5", "UK"), live("6", "Sports")), channels = listOf(channel("a", "A"), channel("b", "B")))
        sync.sync(p, src)
        val sports = liveCat(p, "6").id
        db.channelDao().moveToCategory(chan(p, "a")!!.id, sports)
        src.channels = listOf(channel("a", "A HD"), channel("b", "B"))
        sync.sync(p, src)
        assertEquals("A HD" to sports, chan(p, "a")!!.let { it.name to it.categoryId })
        db.channelDao().clearMove(chan(p, "a")!!.id)
        assertEquals(liveCat(p, "5").id, chan(p, "a")!!.categoryId)
        assertNull(chan(p, "a")!!.movedFrom)

        db.channelDao().moveToCategory(chan(p, "a")!!.id, sports)
        src.liveCats = listOf(live("5", "UK"))
        sync.sync(p, src)
        assertEquals(liveCat(p, "5").id, chan(p, "a")!!.categoryId)
    }

    @Test
    fun countryRedetectedHiddenKept() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("1", "UK| News")))
        sync.sync(p, src)
        assertEquals("GB", liveCat(p, "1").country)
        db.categoryDao().update(liveCat(p, "1").copy(hidden = true, sortOrder = 9))

        src.liveCats = listOf(live("1", "US| News"))
        sync.sync(p, src)

        val c = liveCat(p, "1")
        assertEquals("US", c.country)
        assertTrue(c.hidden)
        assertEquals(9, c.sortOrder)
    }

    @Test
    fun newCategoriesFollowTvLanguageExistingKeepTheirState() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("1", "AR| News"), live("5", "AR| Films")))
        sync.sync(p, src) // setting off: shown
        db.categoryDao().update(liveCat(p, "5").copy(hidden = true))
        val matching = CatalogueSync(db, keepLanguage = { "English" })

        src.liveCats = listOf(live("1", "AR| News"), live("5", "AR| Films"), live("2", "AR| Kids"), live("3", "UK| Kids"), live("4", "Sports"))
        matching.sync(p, src)

        assertFalse(liveCat(p, "1").hidden)
        assertTrue(liveCat(p, "2").hidden)
        assertFalse(liveCat(p, "3").hidden)
        assertFalse(liveCat(p, "4").hidden)
    }

    private suspend fun hiddenAfter(before: List<Pair<String, Boolean>>, new: List<String>, language: String?): List<String> {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = before.map { live(it.first, it.first) })
        sync.sync(p, src)
        before.filter { it.second }.forEach { db.categoryDao().update(liveCat(p, it.first).copy(hidden = true)) }
        src.liveCats = (before.map { it.first } + new).map { live(it, it) }
        CatalogueSync(db, keepLanguage = { language }).sync(p, src)
        return new.filter { liveCat(p, it).hidden }
    }

    /** As the Languages & Countries page shows them: a country switched off stays off, one switched on stays on. */
    @Test fun newCategoriesFollowTheirCountry() = runTest {
        assertEquals("switched off by hand", listOf("PL| Kids"), hiddenAfter(listOf("PL| News" to true, "UK| News" to false), listOf("PL| Kids", "UK| Kids", "DE| Kids"), null))
        assertEquals("one of several hidden", emptyList<String>(), hiddenAfter(listOf("PL| News" to true, "PL| Sport" to false), listOf("PL| Kids"), null))
        assertEquals("a country new to the playlist follows its language", listOf("AT| News"), hiddenAfter(listOf("DE| News" to true), listOf("AT| News"), null))
        assertEquals("another language switched on by hand", listOf("DE| Kids"), hiddenAfter(listOf("PL| News" to false, "PL| Sport" to false, "DE| News" to true), listOf("PL| Kids", "DE| Kids"), "English"))
        assertEquals("only some of it: the TV's language decides", listOf("PL| Kids"), hiddenAfter(listOf("PL| News" to false, "PL| Sport" to true), listOf("PL| Kids"), "English"))
        assertEquals("nothing says what these are in", emptyList<String>(), hiddenAfter(listOf("Movies" to true), listOf("Sports"), "English"))
    }

    /** An app update that recognises more languages: what was in view stays, except a name wrongly taken for the TV's language or changed by the provider. */
    @Test fun aCategoryInViewStaysWhenItsLanguageIsFirstRecognised() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("1", "ASIA| PUNJABI"), live("2", "UK| UKRAINE"), live("3", "Sports")))
        sync.sync(p, src)
        db.categoryDao().update(liveCat(p, "1").copy(country = null)); db.categoryDao().update(liveCat(p, "2").copy(country = "GB"))
        src.liveCats = listOf(live("1", "ASIA| PUNJABI"), live("2", "UK| UKRAINE"), live("3", "PL| Sports"), live("4", "ASIA| TAMIL"))
        val matching = CatalogueSync(db, keepLanguage = { "English" })
        repeat(2) { // the next update knows its language already
            matching.sync(p, src)
            assertEquals(listOf(false, true, true, true), listOf("1", "2", "3", "4").map { liveCat(p, it).hidden })
        }
        assertEquals("lang:Punjabi", liveCat(p, "1").country)
    }

    /** Hidden as another language, and now known to be the TV's. */
    @Test fun aCategoryNowKnownToBeTheTvsLanguageIsShown() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("1", "UK| UKRAINE"), live("2", "UA| News"), live("3", "UK| Adult")))
        sync.sync(p, src)
        db.categoryDao().update(liveCat(p, "1").copy(country = "GB", hidden = true)); db.categoryDao().update(liveCat(p, "3").copy(hidden = true))
        CatalogueSync(db, keepLanguage = { "Ukrainian" }).sync(p, src)
        assertEquals(listOf(false, false, true), listOf("1", "2", "3").map { liveCat(p, it).hidden })
    }

    @Test
    fun preservesChannelCustomisation() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("5", "News")), channels = listOf(channel("101", "BBC One HD", number = 5)))
        sync.sync(p, src)
        db.channelDao().update(chan(p, "101")!!.copy(customName = "BBC1", customNumber = 1, hidden = true, epgOffsetMinutes = 30))

        src.channels = listOf(channel("101", "BBC One FHD", number = 7))
        sync.sync(p, src)

        val c = chan(p, "101")!!
        assertEquals("BBC One FHD", c.name)
        assertEquals(7, c.number)
        assertEquals("BBC1", c.customName)
        assertEquals(1, c.customNumber)
        assertTrue(c.hidden)
        assertEquals(30, c.epgOffsetMinutes)
        assertEquals(liveCat(p, "5").id, c.categoryId)
    }

    @Test
    fun logoFieldsSurviveSync() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("5", "News")), channels = listOf(channel("101", "BBC One", logo = "old.png")))
        sync.sync(p, src)
        db.channelDao().update(chan(p, "101")!!.copy(customLogo = "c", packLogo = "p", builtinLogo = "b"))

        src.channels = listOf(channel("101", "BBC One", logo = "new.png"))
        sync.sync(p, src)

        val c = chan(p, "101")!!
        assertEquals("new.png", c.logo)
        assertEquals("c", c.customLogo); assertEquals("p", c.packLogo); assertEquals("b", c.builtinLogo)
    }

    @Test
    fun channelMovesCategory() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("5", "News"), live("6", "Sport")), channels = listOf(channel("101", "X", cat = "5")))
        sync.sync(p, src)
        src.channels = listOf(channel("101", "X", cat = "6"))
        sync.sync(p, src)
        assertEquals(liveCat(p, "6").id, chan(p, "101")!!.categoryId)
    }

    @Test
    fun deletesRemoved() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("5", "News")), channels = listOf(channel("101", "A"), channel("102", "B")))
        sync.sync(p, src)
        val id101 = chan(p, "101")!!.id
        db.favouriteDao().add(FavouriteEntity(p, Kind.LIVE, id101, addedAt = 1))
        db.favouriteDao().add(FavouriteEntity(p, Kind.LIVE, chan(p, "102")!!.id, addedAt = 2))

        src.channels = listOf(channel("102", "B"))
        sync.sync(p, src)

        assertNull(chan(p, "101"))
        assertEquals(listOf(chan(p, "102")!!.id), db.favouriteDao().list(p, Kind.LIVE).map { it.itemId })
    }

    @Test
    fun hideRuleAppliesToNewOnly() = runTest {
        val p = db.insertTestProvider()
        db.ruleDao().insertHideRule(HideRuleEntity(providerId = p, kind = Kind.LIVE, regex = """^(AR|FR)\b"""))
        val src = FakeSource(liveCats = listOf(live("1", "AR Sports"), live("2", "UK News")))
        sync.sync(p, src)
        db.categoryDao().update(liveCat(p, "1").copy(hidden = false)) // user un-hides

        src.liveCats = listOf(live("1", "AR Sports"), live("2", "UK News"), live("3", "FR Kids"))
        val r = sync.sync(p, src)

        assertTrue(liveCat(p, "3").hidden)
        assertFalse(liveCat(p, "1").hidden)
        assertFalse(liveCat(p, "2").hidden)
        assertEquals(1, r.newlyHidden)
    }

    @Test
    fun newCategoriesSortAfterExisting() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("1", "A"), live("2", "B")))
        sync.sync(p, src)
        db.categoryDao().update(liveCat(p, "1").copy(sortOrder = 20))
        src.liveCats = listOf(live("1", "A"), live("2", "B"), live("3", "C"))
        sync.sync(p, src)
        assertEquals(21, liveCat(p, "3").sortOrder)
    }

    @Test
    fun syncResultCountsAndMovies() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(
            liveCats = listOf(live("5", "News")),
            channels = listOf(channel("101", "A"), channel("101", "A dup"), channel("102", "B")),
            vodCats = listOf(org.imdtv.iptvtv.data.model.Category("9", "Films", Kind.MOVIE)),
            movieList = listOf(Movie("501", "9", "Film", null, 2020, 7.0, "http://h/movie/u/p/501.mkv")),
        )
        val r = sync.sync(p, src)
        assertEquals(SyncResult(categories = 2, channels = 2, movies = 1, series = 0, newlyHidden = 0), r)
        assertEquals("Films", db.categoryDao().byRemoteIds(p, Kind.MOVIE).single().name)
        assertEquals(db.categoryDao().byRemoteIds(p, Kind.MOVIE).single().id, db.movieDao().byProvider(p).single().categoryId)
        assertEquals("nothing new the second time", false, sync.sync(p, src).channelsChanged)
        assertEquals("one gone", true, sync.sync(p, FakeSource(liveCats = src.liveCats, channels = listOf(channel("101", "A")))).channelsChanged)
    }

    @Test
    fun kindSwitchedOffDuringItsFetchIsRemovedAfterwards() = runTest {
        val p = db.insertTestProvider()
        var asked = 0 // on when the movies step starts, off by the time it ends (switched off mid-sync)
        sync.sync(p, FakeSource(movieList = listOf(Movie("501", null, "Film", null, null, null, "http://h/m.mkv"))),
            loads = { it != Kind.MOVIE || asked++ == 0 })
        assertTrue(db.movieDao().byProvider(p).isEmpty())
    }

    @Test
    fun kindSwitchedOffIsRemovedAndNotFetched() = runTest {
        val p = db.insertTestProvider()
        sync.sync(p, FakeSource(channels = listOf(channel("101", "A"))))
        val r = sync.sync(p, FakeSource(channels = listOf(channel("101", "A"))), loads = { it != Kind.LIVE })
        assertEquals(0, r.channels)
        assertTrue(db.channelDao().byProvider(p).isEmpty())
        assertTrue(db.categoryDao().byRemoteIds(p, Kind.LIVE).isEmpty())
    }

    @Test
    fun reportsProgressPerKind() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(channels = listOf(channel("101", "A"), channel("102", "B")))
        val steps = mutableListOf<String>()
        val kinds = mutableListOf<Kind>()
        sync.sync(p, src, onProgress = { steps += it }, onKind = { kinds += it })
        assertEquals(listOf(Kind.LIVE, Kind.MOVIE, Kind.SERIES), kinds)
        assertEquals(
            listOf(
                "Downloading channels…",
                "Saving channels… 2 of 2",
                "Downloading movies… · 2 channels saved",
                "Downloading series… · 2 channels saved", // zero counts are left out
            ),
            steps,
        )
    }

    @Test
    fun seriesDeletionRemovesItsProgressOnly() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(seriesList = listOf(
            org.imdtv.iptvtv.data.model.Series("s1", null, "One", null, null, null),
            org.imdtv.iptvtv.data.model.Series("s2", null, "Two", null, null, null),
        ))
        sync.sync(p, src)
        val s1 = db.seriesDao().byProvider(p).single { it.remoteId == "s1" }
        val s2 = db.seriesDao().byProvider(p).single { it.remoteId == "s2" }
        fun row(id: Long, ep: String) = org.imdtv.iptvtv.data.db.ProgressEntity(p, Kind.SERIES, id, 10, 100, 1, false, ep)
        db.progressDao().upsert(row(s1.id, "e1"))
        db.progressDao().upsert(row(s1.id, "e2"))
        db.progressDao().upsert(row(s2.id, "e1"))
        db.favouriteDao().add(FavouriteEntity(p, Kind.SERIES, s1.id, 1))

        src.seriesList = src.seriesList.filter { it.remoteId == "s2" }
        sync.sync(p, src)

        assertEquals(listOf(s2.id to "e1"), db.progressDao().all(p).map { it.itemId to it.episode })
        assertTrue(db.favouriteDao().list(p, Kind.SERIES).isEmpty())
    }

    @Test
    fun uncategorisedItemsGetSyntheticCategory() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(
            liveCats = listOf(live("5", "News")),
            channels = listOf(channel("101", "In news", cat = "5"), channel("102", "No group", cat = null), channel("103", "Unknown group", cat = "99")),
        )
        val r = sync.sync(p, src)

        val cats = db.categoryDao().observeVisible(p, Kind.LIVE).first()
        val unc = cats.single { it.remoteId == CatalogueSync.UNCATEGORISED }
        assertEquals("Uncategorised", unc.name)
        assertEquals(listOf("102", "103"), db.channelDao().observeByCategory(unc.id).first().map { it.remoteId })
        assertEquals(2, r.categories)

        src.channels = listOf(channel("101", "In news", cat = "5"))
        sync.sync(p, src)
        assertEquals(listOf("5"), db.categoryDao().byRemoteIds(p, Kind.LIVE).map { it.remoteId })
    }

    @Test
    fun skippedCountReported() = runTest {
        val p = db.insertTestProvider()
        val src = FakeSource(liveCats = listOf(live("5", "News")), skippedCount = 3)
        assertEquals(3, sync.sync(p, src).skipped)
    }

    // --- ProviderRepository ---

    private fun TestScope.repo(source: FakeSource, now: () -> Long = { 0L }) = ProviderRepository(
        db = db,
        sync = sync,
        sourceFor = { source },
        prefs = PreferenceDataStoreFactory.create(scope = backgroundScope) { tmp.newFile("prefs.preferences_pb") },
        now = now,
    )

    private fun m3uProvider(epg: List<String>) = ProviderEntity(
        name = "M", type = ProviderType.M3U, url = "http://h/list.m3u", username = null, password = null,
        userAgent = null, streamFormat = StreamFormat.TS, epgOverrideUrls = epg, lastSync = null,
    )

    @Test
    fun addCreatesEpgSourcesAndDefaultRules() = runTest {
        val repo = repo(FakeSource())
        val id = repo.add(m3uProvider(listOf("http://e/1.xml", "http://e/2.xml.gz")))

        val sources = db.epgDao().sources(id)
        assertEquals(listOf("http://e/1.xml", "http://e/2.xml.gz"), sources.map { it.url })
        assertEquals(listOf(0, 1), sources.map { it.priority })
        assertEquals(listOf(0, 0), sources.map { it.offsetMinutes })
        val rules = db.ruleDao().nameRules(id)
        assertEquals(5, rules.size)
        assertTrue(rules.all { it.enabled })
        assertEquals(listOf(0, 1, 2, 3, 4), rules.map { it.order })
        assertEquals(org.imdtv.iptvtv.data.epg.BuiltinRule.entries.map { it.name }, rules.map { it.pattern })
        assertEquals(id, repo.activeProviderId.first())
    }

    @Test
    fun addUsesSourceEpgUrlsWhenNoOverride() = runTest {
        val repo = repo(FakeSource(epg = listOf("http://h/xmltv.php")))
        val id = repo.add(m3uProvider(emptyList()))
        assertEquals(listOf("http://h/xmltv.php"), db.epgDao().sources(id).map { it.url })
    }

    @Test
    fun syncIfStaleOnlySyncsOldCatalogues() = runTest {
        var clock = 0L
        val src = FakeSource(liveCats = listOf(live("5", "News")))
        val repo = repo(src) { clock }
        val id = repo.add(m3uProvider(emptyList()))

        clock = 1_000
        repo.syncIfStale(id) // never synced → syncs
        assertEquals(1_000L, db.providerDao().get(id)!!.lastSync)

        src.liveCats = listOf(live("5", "News"), live("6", "Sport"))
        clock = 1_000 + 1.hours.inWholeMilliseconds
        repo.syncIfStale(id) // fresh → skipped
        assertEquals(1, db.categoryDao().byRemoteIds(id, Kind.LIVE).size)

        clock = 1_000 + 25.hours.inWholeMilliseconds
        repo.syncIfStale(id)
        assertEquals(2, db.categoryDao().byRemoteIds(id, Kind.LIVE).size)
    }

    @Test
    fun removingDeletesItsWholeCatalogue() = runTest {
        val src = FakeSource(liveCats = listOf(live("5", "News")), channels = listOf(channel("1", "BBC")),
            vodCats = listOf(org.imdtv.iptvtv.data.model.Category("9", "Films", Kind.MOVIE)), movieList = listOf(Movie("501", "9", "Film", null, null, null, "http://h/m.mkv")),
            seriesList = listOf(org.imdtv.iptvtv.data.model.Series("s1", null, "One", null, null, null)))
        val repo = repo(src)
        val keep = repo.add(m3uProvider(emptyList()))
        val id = repo.add(m3uProvider(emptyList()))
        repo.syncNow(keep); repo.syncNow(id)
        repo.remove(id)
        assertEquals(listOf(0, 0, 0, 0), listOf(db.channelDao().byProvider(id).size, db.movieDao().byProvider(id).size, db.seriesDao().byProvider(id).size,
            db.categoryDao().byRemoteIds(id, Kind.LIVE).size))
        assertEquals(1, db.channelDao().byProvider(keep).size) // the other playlist untouched
        assertEquals(emptySet<Long>(), repo.removing.value)
    }

    @Test
    fun removingTheActiveProviderClearsActive() = runTest {
        val repo = repo(FakeSource())
        val id = repo.add(m3uProvider(emptyList()))
        repo.remove(id)
        assertNull(db.providerDao().get(id))
        assertNull(repo.activeProviderId.first())
    }

    // The quick insert writes what Room's own would, defaults included.
    @Test fun newRowsAreWholeRows() = runTest {
        val p = db.insertTestProvider()
        val ch = org.imdtv.iptvtv.data.model.Channel(remoteId = "1", categoryRemoteId = "5", name = "It's \"UK\" ☕", logo = null, number = 3, tvgId = "t", streamUrl = "http://h/1.ts", archiveDays = 7)
        sync.sync(p, FakeSource(liveCats = listOf(live("5", "UK")), channels = listOf(ch), movieList = listOf(Movie("9", null, "Film", null, 2001, 7.5, "http://h/9.mkv", 123L))))
        val c = chan(p, "1")!!
        assertEquals(org.imdtv.iptvtv.data.db.ChannelEntity(id = c.id, providerId = p, categoryId = liveCat(p, "5").id, remoteId = "1", name = "It's \"UK\" ☕", logo = null, number = 3, tvgId = "t",
            streamUrl = "http://h/1.ts", archiveDays = 7), c)
        val m = db.movieDao().byProvider(p).single()
        assertEquals(org.imdtv.iptvtv.data.db.MovieEntity(id = m.id, providerId = p, categoryId = m.categoryId, remoteId = "9", name = "Film", poster = null, year = 2001, rating = 7.5, streamUrl = "http://h/9.mkv", addedAt = 123L), m)
    }

    // More than one page of stored rows, with another playlist's rows between them: one gone, one renamed, one new, the rest untouched.
    @Test fun bigListsCompareAcrossPages() = runTest {
        val p = db.insertTestProvider(); val other = db.insertTestProvider()
        fun films(r: IntRange) = r.map { Movie("$it", null, "Film $it", null, null, null, "http://h/$it.mkv", 1L) }
        sync.sync(p, FakeSource(movieList = films(1..2500)))
        sync.sync(other, FakeSource(movieList = films(1..100)))
        sync.sync(p, FakeSource(movieList = films(1..5000)))
        val before = db.movieDao().byProvider(p).associateBy { it.remoteId }
        assertEquals(5000, before.size)
        sync.sync(p, FakeSource(movieList = films(2..5001).map { if (it.remoteId == "4321") it.copy(name = "New name") else it }))
        val after = db.movieDao().byProvider(p).associateBy { it.remoteId }
        assertEquals((2..5001).map { "$it" }.toSet(), after.keys)
        assertEquals("New name", after.getValue("4321").name)
        assertTrue((2..5000).all { before.getValue("$it").id == after.getValue("$it").id })
        assertEquals(100, db.movieDao().byProvider(other).size)
    }

    // --- A provider in trouble ---

    /** Two channels, a film and a show, each a favourite, the film half watched; every category locked. */
    private suspend fun stocked(p: Long): FakeSource {
        fun cat(id: String, kind: Kind) = org.imdtv.iptvtv.data.model.Category(id, id, kind)
        val src = FakeSource(liveCats = listOf(live("5", "UK"), live("6", "Adults")), channels = listOf(channel("a", "A"), channel("b", "B", cat = "6")),
            vodCats = listOf(cat("f", Kind.MOVIE)), movieList = listOf(Movie("m", "f", "Film", null, null, null, "http://h/m")),
            seriesCats = listOf(cat("s", Kind.SERIES)), seriesList = listOf(org.imdtv.iptvtv.data.model.Series("s1", "s", "Show", null, null, null)))
        sync.sync(p, src)
        db.channelDao().byProvider(p).forEach { db.favouriteDao().add(FavouriteEntity(p, Kind.LIVE, it.id, 1)) }
        val film = db.movieDao().byProvider(p).single().id
        db.favouriteDao().add(FavouriteEntity(p, Kind.MOVIE, film, 1))
        db.progressDao().upsert(org.imdtv.iptvtv.data.db.ProgressEntity(p, Kind.MOVIE, film, 90_000, 7_200_000, 10, false))
        db.favouriteDao().add(FavouriteEntity(p, Kind.SERIES, db.seriesDao().byProvider(p).single().id, 1))
        db.categoryDao().update(db.categoryDao().allKinds(p).map { it.copy(parentalLock = true) })
        return src
    }

    private suspend fun stored(p: Long) = listOf(db.channelDao().byProvider(p).size, db.movieDao().byProvider(p).size, db.seriesDao().byProvider(p).size,
        Kind.entries.sumOf { db.favouriteDao().list(p, it).size }, db.progressDao().all(p).size, db.categoryDao().allKinds(p).count { it.parentalLock })

    @Test fun anEmptyAnswerLeavesEverythingAndIsAnError() = runTest {
        val p = db.insertTestProvider()
        stocked(p)
        val before = stored(p)
        assertTrue(runCatching { sync.sync(p, FakeSource()) }.exceptionOrNull() is java.io.IOException)
        assertEquals(before, stored(p))
    }

    @Test fun oneEmptyKindIsKeptWhileTheOthersUpdate() = runTest {
        val p = db.insertTestProvider()
        val src = stocked(p)
        src.movieList = emptyList(); src.vodCats = emptyList(); src.channels = listOf(channel("a", "A2"))
        sync.sync(p, src)
        assertEquals(listOf("A2"), db.channelDao().byProvider(p).map { it.name })
        assertEquals(1, db.movieDao().byProvider(p).size)
        assertEquals(1, db.progressDao().all(p).size)
        assertTrue(db.categoryDao().byRemoteIds(p, Kind.MOVIE).single().parentalLock)
    }

    @Test fun itemsWithoutTheirCategoryListStayInThemAndLocked() = runTest {
        val p = db.insertTestProvider()
        val src = stocked(p)
        src.liveCats = emptyList()
        sync.sync(p, src)
        assertTrue(liveCat(p, "5").parentalLock)
        assertEquals(liveCat(p, "5").id, chan(p, "a")!!.categoryId)
    }

    @Test fun whatIsInACategoryThatCouldNotBeReadStays() = runTest {
        val p = db.insertTestProvider()
        val src = stocked(p)
        src.channels = listOf(channel("c", "C")); src.unreadCats = setOf("6")
        sync.sync(p, src)
        assertEquals("a is gone, b couldn't be asked for", listOf("b", "c"), db.channelDao().byProvider(p).map { it.remoteId }.sorted())
        src.seriesCats = emptyList(); src.seriesList = listOf(org.imdtv.iptvtv.data.model.Series("s2", "vod:1", "Old Show", null, null, null)); src.unreadCats = setOf("s")
        src.seriesCats = listOf(org.imdtv.iptvtv.data.model.Category("vod:1", "Films", Kind.SERIES))
        sync.sync(p, src)
        assertEquals(listOf("s1", "s2"), db.seriesDao().byProvider(p).map { it.remoteId }.sorted())
        assertTrue(db.categoryDao().byRemoteIds(p, Kind.SERIES).single { it.remoteId == "s" }.parentalLock)
    }

    @Test fun clearStillEmptiesAKind() = runTest {
        val p = db.insertTestProvider()
        stocked(p)
        Kind.entries.forEach { sync.clear(p, it) }
        assertEquals(listOf(0, 0, 0, 0, 0, 0), stored(p))
    }
}
