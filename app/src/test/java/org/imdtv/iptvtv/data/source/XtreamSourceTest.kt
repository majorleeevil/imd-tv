package org.imdtv.iptvtv.data.source

import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import org.imdtv.iptvtv.data.model.Channel
import org.imdtv.iptvtv.data.model.Kind
import org.imdtv.iptvtv.data.model.StreamFormat

@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class) // android.util.Log
class XtreamSourceTest {
    private val server = MockWebServer()
    private var authFixture = "auth_ok.json"
    private var authCode = 200
    private var categoryCode = 200

    private fun fixture(name: String) = javaClass.getResource("/xtream/$name")!!.readText()

    @Before
    fun setUp() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val url = request.requestUrl!!
                if (url.encodedPath != "/player_api.php") return MockResponse().setResponseCode(404)
                return when (url.queryParameter("action")) {
                    null -> MockResponse().setResponseCode(authCode).setBody(fixture(authFixture))
                    "get_live_categories" -> MockResponse().setBody(fixture("live_categories.json"))
                    "get_live_streams" -> MockResponse().setBody(when (url.queryParameter("category_id")) {
                        null -> fixture("live_streams.json")
                        "6" -> if (categoryCode != 200) return MockResponse().setResponseCode(categoryCode) else """[{"name":"Only per category","stream_id":601},{"name":"BBC One HD","stream_id":101,"category_id":"6"}]"""
                        else -> "[]"
                    })
                    "get_vod_streams" -> MockResponse().setBody(fixture("vod_streams.json"))
                    "get_series_info" -> MockResponse().setBody(fixture("series_info.json"))
                    else -> MockResponse().setBody("[]")
                }
            }
        }
        server.start()
    }

    @After fun tearDown() = server.shutdown()

    private val base get() = server.url("/").toString().trimEnd('/')

    private fun source(format: StreamFormat = StreamFormat.TS) =
        XtreamSource(base, "u", "p", format, OkHttpClient(), xtreamJson(), userAgent = null)

    private suspend fun channel(id: String, format: StreamFormat = StreamFormat.TS): Channel =
        source(format).liveChannels().single { it.remoteId == id }

    /** Email 11 Dec: a panel that leaves a category out of the full list gives it when asked for that category. */
    @Test
    fun emptyCategoryAskedOnItsOwn() = runTest {
        val all = source().liveChannels()
        assertEquals("6", all.single { it.remoteId == "601" }.categoryRemoteId)
        assertEquals("5", all.single { it.remoteId == "101" }.categoryRemoteId) // already listed: not duplicated or moved
        assertEquals(5, all.size)
    }

    @Test
    fun aCategoryThatCouldNotBeAskedForIsTold() = runTest {
        categoryCode = 502
        val s = source(); s.liveCategories()
        assertEquals(4, s.liveChannels().size)
        assertTrue(s.unread(Kind.LIVE, "6")); assertTrue(!s.unread(Kind.LIVE, "5")); assertTrue(!s.unread(Kind.MOVIE, "6"))
        categoryCode = 404 // the panel says no: it isn't there
        assertTrue(!source().apply { liveChannels() }.unread(Kind.LIVE, "6"))
    }

    /** #75: an archive with no length is still catch-up. */
    @Test
    fun catchUpDays() = runTest {
        assertEquals(null, channel("101").archiveDays)
        assertEquals(3, channel("103").archiveDays)
        assertEquals(7, channel("104").archiveDays)
    }

    @Test
    fun mapsLiveStreams() = runTest {
        val c = channel("101")
        assertEquals("5", c.categoryRemoteId)
        assertEquals(1, c.number)
        assertEquals("bbc1.uk", c.tvgId)
        assertEquals("BBC One HD", c.name)
        assertEquals("http://l/101.png", c.logo)
        assertTrue(c.streamUrl, c.streamUrl.endsWith("/live/~iptvu~/~iptvp~/101.ts"))
    }

    @Test
    fun lenientFields() = runTest {
        val c = channel("102")
        assertNull(c.logo)
        assertNull(c.number)
        assertNull(c.tvgId)
        val noExt = source().movies().single { it.remoteId == "502" }
        assertNull(noExt.rating)
        assertNull(noExt.poster)
        assertNull(noExt.categoryRemoteId)
    }

    @Test
    fun categoryIdsAsNumbersOrStrings() = runTest {
        assertEquals(listOf("5", "6"), source().liveCategories().map { it.remoteId })
    }

    @Test
    fun mapsMovies() = runTest {
        val m = source().movies().single { it.remoteId == "501" }
        assertEquals(7.4, m.rating!!, 0.001)
        assertEquals(2021, m.year)
        assertTrue(m.streamUrl!!.endsWith("/movie/~iptvu~/~iptvp~/501.mkv"))
    }

    @Test
    fun hlsFormat() = runTest {
        assertTrue(channel("101", StreamFormat.HLS).streamUrl.endsWith("/live/~iptvu~/~iptvp~/101.m3u8"))
    }

    @Test
    fun seriesInfo() = runTest {
        val d = source().seriesDetail("77")
        assertEquals(5, d.episodes.size) // fixture repeats 8001: duplicates dropped
        val s2e1 = d.episodes.single { it.season == 2 && it.number == 1 }
        assertTrue(s2e1.streamUrl, s2e1.streamUrl.endsWith("/series/~iptvu~/~iptvp~/9001.mkv"))
        assertEquals(2800, s2e1.durationSecs)
        assertEquals("http://b/1.jpg", d.backdrop)
        assertEquals("Harbour Lights", d.series.name)
        assertEquals(2019, d.series.year)
        assertEquals(2, d.episodes.single { it.remoteId == "8002" }.number)
    }

    @Test
    fun epgUrl() {
        assertEquals(listOf("$base/xmltv.php?username=%7Eiptvu%7E&password=%7Eiptvp%7E"), source().epgUrls())
    }

    @Test
    fun credentialsAreUrlEncoded() = runTest {
        val src = XtreamSource(base, "u ser", "p&s/1#", StreamFormat.TS, OkHttpClient(), xtreamJson(), userAgent = null)
        val c = src.liveChannels().single { it.remoteId == "101" }
        // Saved links hold placeholders; the login is filled in (encoded) at play time.
        val played = org.imdtv.iptvtv.data.security.withLogin(c.streamUrl, org.imdtv.iptvtv.data.security.Login("u ser", "p&s/1#"))
        assertTrue(played, played.endsWith("/live/u%20ser/p&s%2F1%23/101.ts"))
        assertEquals("p&s/1#", okhttp3.HttpUrl.Companion.run { played.toHttpUrl() }.pathSegments[2])
        val login = org.imdtv.iptvtv.data.security.Login("u ser", "p&s/1#")
        val epg = okhttp3.HttpUrl.Companion.run { org.imdtv.iptvtv.data.security.withLogin(src.epgUrls().single(), login).toHttpUrl() }
        assertEquals("p&s/1#", epg.queryParameter("password"))
        assertEquals("u ser", epg.queryParameter("username"))
        val ep = src.seriesDetail("77").episodes.first()
        assertEquals("p&s/1#", okhttp3.HttpUrl.Companion.run { org.imdtv.iptvtv.data.security.withLogin(ep.streamUrl, login).toHttpUrl() }.pathSegments[2])
    }

    @Test
    fun authFailure() = runTest {
        authFixture = "auth_fail.json"
        try {
            source().liveCategories()
            fail("expected XtreamAuthException")
        } catch (e: XtreamAuthException) {
            // expected
        }
    }

    @Test
    fun http401IsAuthFailure() = runTest {
        authCode = 401
        try {
            source().liveChannels()
            fail("expected XtreamAuthException")
        } catch (e: XtreamAuthException) {
            // expected
        }
    }

    @Test fun maxConnectionsReadsUserInfo() = runTest {
        authFixture = "auth_limit2.json"
        assertEquals(2, source().maxConnections())
    }

    @Test fun maxConnectionsNullOnErrorOrZero() = runTest {
        authFixture = "auth_limit0.json"
        assertNull(source().maxConnections())
        authCode = 500
        assertNull(source().maxConnections())
        authFixture = "auth_ok.json"; authCode = 200
        assertNull(source().maxConnections()) // field missing
    }

    // The big lists take whatever panels send: numbers as text, objects where text belongs, junk entries, null.
    @Test fun bigListsAreLenient() = runTest {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest) = MockResponse().setBody(when (request.requestUrl!!.queryParameter("action")) {
                null -> fixture("auth_ok.json")
                "get_vod_streams" -> """ [{"num":1,"name":" A ","stream_id":7,"rating":"","year":"2001.0","category_id":["x"],"extra":{"a":[1,{}]},"container_extension":"mkv","added":1700000000},
                    null, "junk", {"name":"no id"}, {"stream_id":"a b/c","name":null,"rating":"7.5","container_extension":null}]"""
                "get_series" -> """{"error":"none"}"""
                else -> "[]"
            })
        }
        val s = source(); val m = s.movies()
        assertEquals(2, m.size)
        assertEquals(org.imdtv.iptvtv.data.model.Movie("7", null, "A", null, 2001, null, m[0].streamUrl, 1_700_000_000_000), m[0])
        assertTrue(m[0].streamUrl, m[0].streamUrl!!.endsWith("/movie/~iptvu~/~iptvp~/7.mkv"))
        assertTrue(m[1].streamUrl, m[1].streamUrl!!.endsWith("/a%20b%2Fc.mp4"))
        assertEquals("a b/c", m[1].name); assertEquals(7.5, m[1].rating!!, 0.0)
        assertEquals(0, s.series().size)
    }

    // A list cut off half-way must fail: read as complete, it would delete the rest of the catalogue.
    @Test fun cutOffListFails() = runTest {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest) = MockResponse().setBody(if (request.requestUrl!!.queryParameter("action") == null) fixture("auth_ok.json") else """[{"stream_id":1,"name":"A"},{"stream_id":2""")
        }
        assertTrue(runCatching { source().movies() }.exceptionOrNull() is java.io.IOException)
    }

    @Test fun yearsAndRatings() {
        assertEquals(listOf(2019, 1999, null, null, null, null), listOf("2019-05-06", " 1999", "199", "May 2019", "", null).map(::yearOf))
        assertEquals(listOf(7.5, 7.0, -1.0, null, null, null), listOf("7.5", "7", "-1", "N/A", "7.5/10", "").map(::quickDouble))
    }
}
