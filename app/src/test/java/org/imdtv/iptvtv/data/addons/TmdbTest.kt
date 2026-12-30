package org.imdtv.iptvtv.data.addons

import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.shadows.ShadowLog

@RunWith(RobolectricTestRunner::class)
class TmdbTest {
    private val server = MockWebServer()
    private val client = TmdbClient(OkHttpClient(), server.url("/"))
    private val rows = HashMap<String, TmdbScoreEntity>()
    private val dao = object : TmdbDao {
        override suspend fun get(key: String) = rows[key]
        override suspend fun put(row: TmdbScoreEntity) { rows[row.key] = row }
    }
    private var clock = 1_000_000L
    private val ratings = TmdbRatings(client, dao) { clock }

    @After fun stop() = server.shutdown()

    private fun found(avg: Double, votes: Int) =
        MockResponse().setBody("""{"results":[{"id":603,"vote_average":$avg,"vote_count":$votes},{"id":1,"vote_average":2.0,"vote_count":99}]}""")

    @Test fun v3KeyGoesInTheQueryAndTitleIsCleaned() = runTest {
        server.enqueue(found(8.234, 25000))
        assertEquals(8.2, ratings.score("abc123", false, "EN - The Matrix (1999)", null)!!, 0.0)
        val r = server.takeRequest()
        assertEquals("/3/search/movie", r.requestUrl!!.encodedPath)
        assertEquals("The Matrix", r.requestUrl!!.queryParameter("query"))
        assertEquals("1999", r.requestUrl!!.queryParameter("year"))
        assertEquals("abc123", r.requestUrl!!.queryParameter("api_key"))
        assertNull(r.getHeader("Authorization"))
        assertEquals(TmdbStatus.OK, ratings.status.value)
    }

    @Test fun v4TokenGoesAsBearerAndSeriesUseTvSearch() = runTest {
        server.enqueue(found(7.0, 100))
        assertEquals(7.0, ratings.score("eyJhbGciOi.x.y", true, "Severance", 2022)!!, 0.0)
        val r = server.takeRequest()
        assertEquals("/3/search/tv", r.requestUrl!!.encodedPath)
        assertEquals("2022", r.requestUrl!!.queryParameter("first_air_date_year"))
        assertNull(r.requestUrl!!.queryParameter("api_key"))
        assertEquals("Bearer eyJhbGciOi.x.y", r.getHeader("Authorization"))
    }

    @Test fun seasonGivesEpisodesByNumber() = runTest {
        server.enqueue(found(8.0, 100))
        server.enqueue(MockResponse().setBody("""{"episodes":[{"episode_number":1,"overview":"It starts.","still_path":"/a.jpg","vote_average":8.14,"vote_count":50,"air_date":"2022-02-18"},
            {"episode_number":2,"overview":"","still_path":null,"vote_average":9.0,"vote_count":2,"air_date":null}]}"""))
        val eps = ratings.season("k", "Severance", 2022, 1, "de")
        server.takeRequest()
        assertEquals("/3/tv/603/season/1", server.takeRequest().requestUrl!!.encodedPath)
        assertEquals(TmdbEpisode("It starts.", "https://image.tmdb.org/t/p/w500/a.jpg", 8.1, "2022-02-18"), eps[1])
        assertEquals(TmdbEpisode(null, null, null, null), eps[2])
    }

    @Test fun fewerThanTenVotesGivesNoScore() = runTest {
        server.enqueue(found(9.9, 9))
        assertNull(ratings.score("k", false, "Tiny Film", null))
        assertEquals(1, rows.size) // the miss is cached
    }

    @Test fun refusedAndBusyAreNotCachedAndNeverLogTheKey() = runTest {
        server.enqueue(MockResponse().setResponseCode(401))
        assertNull(ratings.score("s3cretkey", false, "Alien", 1979))
        assertEquals(TmdbStatus.REFUSED, ratings.status.value)
        assertNull(ratings.score("s3cretkey", false, "Aliens", 1986)) // a refused key asks no more (a screen of posters)
        assertEquals(1, server.requestCount)
        server.enqueue(MockResponse().setResponseCode(429))
        assertNull(ratings.score("otherkey", false, "Alien", 1979))
        assertEquals(TmdbStatus.BUSY, ratings.status.value)
        assertTrue(rows.isEmpty())
        assertFalse(ShadowLog.getLogs().any { "s3cretkey" in it.msg })
    }

    @Test fun cacheHitsUntilExpiry() = runTest {
        server.enqueue(found(6.5, 50))
        ratings.score("k", false, "Heat", 1995)
        clock += TmdbRatings.HIT_MS - 1
        assertEquals(6.5, ratings.score("k", false, "Heat", 1995)!!, 0.0)
        assertEquals(1, server.requestCount)
        clock += 2
        server.enqueue(found(7.5, 50))
        assertEquals(7.5, ratings.score("k", false, "Heat", 1995)!!, 0.0)
        assertEquals(2, server.requestCount)
    }

    @Test fun missIsRetriedAfterADay() = runTest {
        server.enqueue(MockResponse().setBody("""{"results":[]}"""))
        assertNull(ratings.score("k", false, "Nothing", null))
        clock += TmdbRatings.MISS_MS + 1
        server.enqueue(found(5.0, 10))
        assertEquals(5.0, ratings.score("k", false, "Nothing", null)!!, 0.0)
    }

    @Test fun noKeyAsksNothing() = runTest {
        assertNull(ratings.score(" ", false, "Heat", null))
        assertEquals(0, server.requestCount)
    }

    @Test fun checkReportsTheKey() = runTest {
        server.enqueue(MockResponse().setBody("{}"))
        assertEquals(TmdbStatus.OK, client.check("k"))
        server.enqueue(MockResponse().setResponseCode(401))
        assertEquals(TmdbStatus.REFUSED, client.check("k"))
    }

    // #280: the language's own logo before the English one, never an .svg.
    @Test fun detailsGiveLogoAndCast() = runTest {
        server.enqueue(MockResponse().setBody("""{"images":{"logos":[{"file_path":"/a.svg","iso_639_1":"de"},{"file_path":"/en.png","iso_639_1":"en"},{"file_path":"/de.png","iso_639_1":"de"}]},
            "credits":{"cast":[{"name":"Al Pacino","character":"Vincent","profile_path":"/p.jpg"},{"name":"Extra","character":"","profile_path":null}],
            "crew":[{"id":7,"name":"Art Linson","job":"Producer"},{"id":8,"name":"Someone","job":"Editor"},{"id":9,"name":"Michael Mann","job":"Producer"},{"id":9,"name":"Michael Mann","job":"Director"}]}}"""))
        val d = client.details("k", false, 949, "de")
        assertEquals("https://image.tmdb.org/t/p/w500/de.png", d.logo)
        assertEquals(listOf(TmdbActor("Al Pacino", "Vincent", "https://image.tmdb.org/t/p/w185/p.jpg"), TmdbActor("Extra", null, null)), d.cast)
        // Who directed first, one entry a person, no other jobs.
        assertEquals(listOf("Michael Mann" to listOf(TmdbJob.DIRECTOR, TmdbJob.PRODUCER), "Art Linson" to listOf(TmdbJob.PRODUCER)), d.crew.map { it.name to it.jobs })
    }

    @Test fun plotInTheLanguageElseEnglish() = runTest {
        val body = """{"overview":"A heist.","translations":{"translations":[{"iso_639_1":"de","data":{"overview":"Ein Coup."}},{"iso_639_1":"fr","data":{"overview":""}}]}}"""
        listOf("de" to "Ein Coup.", "fr" to "A heist.", "en" to "A heist.").forEach { (l, plot) -> server.enqueue(MockResponse().setBody(body)); assertEquals(plot, client.details("k", false, 1, l).plot) }
    }

    @Test fun aYearOneOffStillFindsTheSameTitle() = runTest {
        server.enqueue(MockResponse().setBody("""{"results":[]}"""))
        server.enqueue(MockResponse().setBody("""{"results":[{"id":1,"title":"Heat Wave","release_date":"1996-01-01"},{"id":2,"title":"Heat","release_date":"1995-12-15"}]}"""))
        assertEquals(2L, client.search("k", false, "Heat", 1996).id)
    }

    @Test fun peopleAreFoundByNameNotByATitle() = runTest {
        val body = """{"results":[{"id":1,"name":"Tom Hanks","popularity":50.0},{"id":2,"name":"Tom Hanks Jr","popularity":1.0},{"id":3,"name":"Alien Ant","popularity":2.0}]}"""
        listOf("tom hanks" to 1L, "Tom Han" to 1L, "alien" to null).forEach { (q, id) ->
            server.enqueue(MockResponse().setBody(body)); assertEquals(q, id, client.person("k", q)?.id)
        }
        assertNull(client.person("k", "tom")) // too short to ask
    }

    @Test fun aPersonsTitlesActedOrDirectedNotTalkShows() = runTest {
        val body = """{"cast":[{"media_type":"movie","title":"Big","release_date":"1988-06-03","popularity":5},{"media_type":"tv","name":"Late Show","first_air_date":"2015-01-01","popularity":99,"genre_ids":[10767]}],
            "crew":[{"media_type":"movie","title":"Larry Crowne","release_date":"2011-06-30","popularity":9,"job":"Director"},{"media_type":"movie","title":"Produced","release_date":"2001-01-01","popularity":70,"job":"Producer"}]}"""
        server.enqueue(MockResponse().setBody(body))
        assertEquals(listOf("MOVIE|larry crowne|2011", "MOVIE|big|1988"), client.personTitles("k", 31).map { it.key })
        // A producer opened from the Starring page: what they produced too.
        server.enqueue(MockResponse().setBody(body))
        assertEquals("MOVIE|produced|2001", client.personTitles("k", 31, produced = true).first().key)
    }

    @Test fun introAndRecapFromIntroDb() = runTest {
        val db = IntroDb(OkHttpClient(), server.url("/"))
        server.enqueue(MockResponse().setBody("""{"intro":{"start_ms":60000,"end_ms":90000,"confidence":0.9},"recap":{"start_ms":null,"end_ms":45000},"outro":null}"""))
        assertEquals(listOf(SkipPart(0, 45_000, true), SkipPart(60_000, 90_000)), db.parts("tt0903747", 1, 2))
        assertEquals("/segments?imdb_id=tt0903747&season=1&episode=2", server.takeRequest().path)
        server.enqueue(MockResponse().setBody("""{"intro":null,"recap":null,"outro":null}"""))
        assertTrue(db.parts("tt1", 1, 1).isEmpty())
    }
}
