package org.imdtv.iptvtv.data.sports

import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.time.LocalDate

/** #58: answers that can't have changed are read from the cache instead of asking ESPN again. */
class EspnClientTest {
    private val asked = mutableListOf<String>()
    private var code = 200
    private var answer: (String) -> String = { """{"events":[],"children":[]}""" }
    private val agents = mutableListOf<String?>()
    private val http = OkHttpClient.Builder().addInterceptor { chain ->
        asked += chain.request().url.toString(); agents += chain.request().header("User-Agent")
        Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(code).message("OK")
            .body(answer(chain.request().url.toString()).toResponseBody("application/json".toMediaType())).build()
    }.build()
    private val espn = EspnClient(http, Json, kotlin.io.path.createTempDirectory("espn").toFile())
    private val pl = leagueById("soccer/eng.1")!!

    @Test fun pastDaysAndStandingsAreAskedOnceTodayEveryTime() = runBlocking {
        repeat(2) { espn.day(listOf(pl), LocalDate.now().minusDays(5)) }
        repeat(2) { espn.standings(pl) }
        repeat(2) { espn.day(listOf(pl), LocalDate.now()) }
        assertEquals(4, asked.size) // past day 1, standings 1, today 2
        assertTrue(agents.all { it!!.startsWith("IMD TV/") })
    }

    /** Reddit, 23 Dec: Arsenal's Champions League defeat was in the Premier League table's last five. */
    @Test fun lastFiveAreTheLeaguesOwnThisSeason() = runBlocking {
        val now = java.time.YearMonth.now()
        // One a month for team 1 (W D L, then last season's W); a put-off game counts for nothing, whatever ESPN's own form says.
        fun game(m: Long, day: Int, a: Int, b: Int, season: Int = 2026, done: Boolean = true) = """{"id":"$m$day","date":"${now.minusMonths(m)}-0${day}T15:00Z","season":{"year":$season},
            "status":{"type":{"state":"post","completed":$done}},"competitions":[{"competitors":[{"id":"1","score":"$a","form":"LLLLL"},{"id":"2","score":"$b","form":"LLLLL"}]}]}"""
        answer = { url ->
            val m = (0L..9L).first { url.endsWith("dates=" + now.minusMonths(it).toString().replace("-", "")) }
            """{"events":[${when (m) { 0L -> game(0, 1, 2, 1) + "," + game(0, 2, 0, 0, done = false); 1L -> game(1, 1, 1, 1) + "," + game(1, 2, 0, 3); 2L -> game(2, 1, 4, 0, season = 2025); else -> "" }}]}"""
        }
        assertEquals(mapOf("1" to "DLW", "2" to "DWL"), espn.lastFive(pl, setOf("1", "2")))
        assertEquals(3, asked.size) // stops at last season
    }

    @Test fun emptyDaysAheadAreOneRequestPerSportsDbLeague() = runBlocking {
        for (d in 1L..4L) espn.day(listOf(leagueById("darts/4554")!!), LocalDate.now().plusDays(d))
        assertEquals(1, asked.size)
        assertTrue("eventsnextleague" in asked.single())
    }

    @Test fun espnIsLeftAloneOnceItRefuses() = runBlocking {
        code = 429
        repeat(3) { espn.day(listOf(pl), LocalDate.now()) }
        assertEquals(1, asked.size)
    }

    @Test fun oneEspnHostRefusingAsksTheOtherAndKeepsGoing() = runBlocking {
        val refused = "site.web.api.espn.com"
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            val url = chain.request().url.toString(); asked += url
            val no = chain.request().url.host == refused
            Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(if (no) 403 else 200).message("OK")
                .body((if (no) "<HTML>Access Denied</HTML>" else """{"events":[],"children":[]}""").toResponseBody("application/json".toMediaType())).build()
        }.build()
        val espn = EspnClient(http, Json, kotlin.io.path.createTempDirectory("espn").toFile())
        repeat(2) { assertTrue(espn.day(listOf(pl), LocalDate.now()) != null) }
        assertEquals(4, asked.size) // each day: the refused host, then the other; no pause
        assertTrue(asked.count { "://site.api.espn.com/" in it } == 2)
    }

    @Test fun aBusyBoxingDayShowsEveryCard() = runBlocking {
        val day = LocalDate.now()
        fun card(n: Int, d: LocalDate = day) = """{"idEvent":"$n","strEvent":"A$n vs B$n","intRound":"$n","strSeason":"2026","dateEvent":"$d","strTimestamp":"${d}T20:00:00","strTime":"20:00:00","strStatus":"NS"}"""
        // Cards 9 to 13 are the day's; its answer has three of them.
        answer = { url -> Regex("r=(\\d+)").find(url)?.groupValues?.get(1)?.toInt()?.let { """{"events":[${card(it, if (it in 9..13) day else day.plusDays(7))}]}""" }
            ?: """{"events":[${listOf(10, 11, 12).joinToString(",") { card(it) }}]}""" }
        val games = espn.day(listOf(leagueById("boxing/4445")!!), day)!!.value
        assertEquals((9..13).toSet(), games.map { it.id.removePrefix("sdb").toInt() }.toSet())
        assertEquals(5, asked.size) // the day, 13, 14 (another day's), 9, 8
    }

    @Test fun theDayBeforeIsNotReadAgainEveryMinute() = runBlocking {
        repeat(3) { espn.day(listOf(leagueById("basketball/nba")!!), LocalDate.now()) }
        assertEquals(4, asked.size) // today three times, yesterday once
    }

    @Test fun yesterdayHasItsGamesFromJustAfterMidnight() = runBlocking {
        val yesterday = LocalDate.now().minusDays(1)
        val start = yesterday.atTime(0, 30).atZone(java.time.ZoneId.systemDefault()).toInstant()
        fun team(id: Int, at: String) = """{"id":"$id","homeAway":"$at","score":"1","team":{"id":"$id","displayName":"T$id","shortDisplayName":"T$id","abbreviation":"T$id"}}"""
        val before = "dates=" + yesterday.minusDays(1).toString().replace("-", "")
        answer = { url -> if (before !in url) """{"events":[]}""" else
            """{"events":[{"id":"9","date":"$start","status":{"type":{"state":"post","shortDetail":"FT"}},"competitions":[{"competitors":[${team(1, "home")},${team(2, "away")}]}]}]}""" }
        assertEquals(listOf("9"), espn.day(listOf(leagueById("basketball/nba")!!), yesterday)!!.value.map { it.id })
    }
}
