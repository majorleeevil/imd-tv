package org.imdtv.iptvtv.player

import androidx.media3.common.C
import androidx.media3.common.Player
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.imdtv.iptvtv.data.db.ProgressDao
import org.imdtv.iptvtv.data.db.ProgressEntity
import org.imdtv.iptvtv.data.model.Episode
import org.imdtv.iptvtv.data.model.Kind

/** Under this, a start isn't worth remembering (and doesn't overwrite what was saved before). */
const val MIN_PROGRESS_MS = 30_000L

/** Played to the end: 95 % in, or under 2 minutes (the credits) left. */
fun isWatched(positionMs: Long, durationMs: Long) =
    durationMs > 0 && (positionMs >= durationMs * 95 / 100 || durationMs - positionMs < 120_000)

/** Where a movie with [row] starts: where it was left, or the start if never played or watched. */
fun resumeAt(row: ProgressEntity?): Long = row?.takeIf { !it.completed }?.positionMs ?: 0

/** The episode a series' main button plays: [resume] true = carry on from [startMs]. */
data class NextEpisode(val episode: Episode, val startMs: Long, val resume: Boolean)

/**
 * The last episode in progress, else the one after the last watched (back to the first after the finale), else the first.
 * [rows] are this series' progress rows; rows of episodes no longer listed are ignored.
 */
fun nextEpisode(episodes: List<Episode>, rows: List<ProgressEntity>): NextEpisode? {
    val eps = episodes.sortedWith(compareBy({ it.season }, { it.number }))
    val first = eps.firstOrNull() ?: return null
    val latest = rows.filter { r -> eps.any { it.remoteId == r.episode } }.maxByOrNull { it.updatedAt }
        ?: return NextEpisode(first, 0, false)
    val i = eps.indexOfFirst { it.remoteId == latest.episode }
    return if (!latest.completed) NextEpisode(eps[i], latest.positionMs, true)
    else NextEpisode(eps.getOrNull(i + 1) ?: first, 0, false)
}

/** How many episodes are left from [next] on, itself included; specials (season 0) only count among themselves. */
fun episodesLeft(episodes: List<Episode>, next: Episode): Int =
    if (next.season == 0) episodes.count { it.season == 0 && it.number >= next.number }
    else episodes.count { it.season > next.season || it.season == next.season && it.number >= next.number }

/** [ep] and those before it: its own season only for a special. */
fun episodesUpTo(episodes: List<Episode>, ep: Episode): List<Episode> =
    episodes.filter { (it.season > 0 || ep.season == 0) && (it.season < ep.season || it.season == ep.season && it.number <= ep.number) }
        .sortedWith(compareBy({ it.season }, { it.number }))

/** The Next episode button shows this long before the end; nothing under [NEXT_MIN_MS] long gets one. */
const val NEXT_MS = 25_000L // user, 2 Dec
private const val NEXT_MIN_MS = 120_000L

/** How far across the Next episode button its shade is (0–1); null = not in the last [NEXT_MS]. Follows the position: a pause holds it, a seek back hides it. */
fun nextShade(positionMs: Long, durationMs: Long): Float? =
    if (durationMs < NEXT_MIN_MS || positionMs < durationMs - NEXT_MS) null else ((positionMs - (durationMs - NEXT_MS)).toFloat() / NEXT_MS).coerceIn(0f, 1f)

/** The episode after [remoteId], into the next season; null after the last. */
fun episodeAfter(episodes: List<Episode>, remoteId: String): Episode? =
    episodes.sortedWith(compareBy({ it.season }, { it.number })).let { eps ->
        eps.indexOfFirst { it.remoteId == remoteId }.takeIf { it >= 0 }?.let { eps.getOrNull(it + 1) }
    }

/**
 * Remembers where the movie or episode playing now is: whenever the player stops (Back, Home, a tab change) and every
 * 30 s, so a crash or power cut loses little. Writes run on [scope] (the app's), so they finish after the screen is gone.
 */
class WatchProgress(private val player: PlayerManager, private val dao: ProgressDao, private val scope: CoroutineScope,
                    /** Also tells a media server (after the row is saved). */ private val report: suspend (ProgressEntity) -> Unit = {}) {
    private data class Watching(val providerId: Long, val kind: Kind, val itemId: Long, val episode: String, val urls: List<String>,
                                /** Catch-up: the programme's length and where to save its place, instead of a [ProgressEntity]. */ val lengthMs: Long = 0, val onSave: ((positionMs: Long, done: Boolean) -> Unit)? = null)
    private var watching: Watching? = null
    private var ticker: Job? = null
    /** The last write, to wait for before the history is sent to the sync master. */
    var saved: Job? = null
        private set

    init { player.beforeStop = ::save }

    /** Call right after starting [url] (main thread). [episode]: the episode's remoteId, "" for a movie. */
    fun start(providerId: Long, kind: Kind, itemId: Long, episode: String, url: String) {
        begin(Watching(providerId, kind, itemId, episode, listOf(url)))
    }

    /** A catch-up programme, right after starting it. [urls]: its link and the one played if that fails. */
    fun startCatchUp(urls: List<String>, lengthMs: Long, onSave: (positionMs: Long, done: Boolean) -> Unit) = begin(Watching(0, Kind.LIVE, 0, "", urls, lengthMs, onSave))

    private fun begin(w: Watching) {
        watching = w
        ticker?.cancel()
        ticker = scope.launch(Dispatchers.Main) { while (true) { delay(30_000); save() } }
    }

    /** Main thread (reads the player). */
    fun save() {
        val w = watching ?: return
        val now = player.playingUrl.value ?: return // stopped or in the background: nothing playing to read
        if (now !in w.urls) { watching = null; ticker?.cancel(); return } // something else plays now
        val p = player.player
        val pos = p.currentPosition
        // Catch-up: a programme still on air has no end yet, so its length is the guide's.
        val dur = w.lengthMs.takeIf { it > 0 } ?: p.duration.takeIf { it != C.TIME_UNSET && it > 0 } ?: 0
        val done = p.playbackState == Player.STATE_ENDED || isWatched(pos, dur)
        if (!done && pos < MIN_PROGRESS_MS) return
        w.onSave?.let { it(pos, done); return }
        val row = ProgressEntity(w.providerId, w.kind, w.itemId, if (done) 0 else pos, dur, System.currentTimeMillis(), done, w.episode)
        saved = scope.launch { dao.upsert(row); report(row) }
    }
}
