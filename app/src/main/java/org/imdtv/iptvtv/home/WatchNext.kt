package org.imdtv.iptvtv.home

import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.media.tv.TvContract
import android.media.tv.TvContract.WatchNextPrograms as W
import android.os.Build
import android.util.Log
import androidx.annotation.RequiresApi
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.launch
import org.imdtv.iptvtv.MainActivity
import org.imdtv.iptvtv.data.catalogue.channelStrip
import org.imdtv.iptvtv.data.catalogue.displayName
import org.imdtv.iptvtv.data.db.AppDatabase
import org.imdtv.iptvtv.data.model.Kind
import org.imdtv.iptvtv.data.db.ProgressEntity
import org.imdtv.iptvtv.data.logos.shownLogo
import org.imdtv.iptvtv.data.settings.AppSettings

/**
 * #67: the Android TV home screen's Play Next row: the last live channel, and the movies and series of the app's own Continue
 * watching. Only this app's rows are read or changed. Boxes without the TV provider (Fire TV, Android 7) get nothing.
 */
class WatchNext(private val context: Context, private val db: AppDatabase, private val settings: Flow<AppSettings>, private val active: Flow<Long?>) {
    private data class Card(val key: String, val type: Int, val next: Int, val title: String, val poster: String?, val ratio: Int,
                            val engaged: Long, val positionMs: Long = 0, val durationMs: Long = 0, val live: Boolean = false)

    private var liveId: Long? = null
    private var liveAt = 0L

    @OptIn(ExperimentalCoroutinesApi::class)
    fun start(scope: CoroutineScope) {
        if (Build.VERSION.SDK_INT < 26) return
        scope.launch {
            combine(settings, active.filterNotNull().flatMapLatest { db.progressDao().observeShown(it) }) { s, rows -> s to rows }
                .mapLatest { (s, rows) -> cards(s, rows) }.distinctUntilChanged().collect { publish(it) }
        }
    }

    private suspend fun cards(s: AppSettings, rows: List<ProgressEntity>): List<Card> {
        if (s.parentalOn) return emptyList() // locked channels and films would show on the home screen
        val out = ArrayList<Card>()
        if (s.homeLive) s.lastLiveChannelId?.let { db.channelDao().get(it) }?.let { ch ->
            if (ch.id != liveId) { liveId = ch.id; liveAt = System.currentTimeMillis() }
            val name = ch.displayName(channelStrip(db.providerDao().get(ch.providerId)?.nameStrip, s.removeNameSymbols))
            out += Card(LIVE, W.TYPE_CHANNEL, W.WATCH_NEXT_TYPE_NEXT, name, shownLogo(ch, s.logoOrder).web(), W.ASPECT_RATIO_1_1, liveAt, live = true)
        }
        if (s.homeVod) {
            // As Continue watching: movies left part-way, series with an episode in progress or watched in the last 30 days.
            val recent = System.currentTimeMillis() - 30L * 24 * 3600_000
            val shown = rows.distinctBy { it.kind to it.itemId }
                .filter { (it.kind == Kind.MOVIE && !it.completed) || (it.kind == Kind.SERIES && (!it.completed || it.updatedAt > recent)) }.take(MAX_VOD)
            val movies = db.movieDao().byIds(shown.filter { it.kind == Kind.MOVIE }.map { it.itemId }).associateBy { it.id }
            val series = db.seriesDao().byIds(shown.filter { it.kind == Kind.SERIES }.map { it.itemId }).associateBy { it.id }
            shown.forEach { r ->
                if (r.kind == Kind.MOVIE) movies[r.itemId]?.let { m ->
                    out += Card("MOVIE:${m.id}", W.TYPE_MOVIE, W.WATCH_NEXT_TYPE_CONTINUE, m.name, m.poster.web(), W.ASPECT_RATIO_2_3,
                        r.updatedAt, r.positionMs, r.durationMs)
                } else series[r.itemId]?.let { se ->
                    out += Card("SERIES:${se.id}", W.TYPE_TV_SERIES, if (r.completed) W.WATCH_NEXT_TYPE_NEXT else W.WATCH_NEXT_TYPE_CONTINUE, se.name,
                        se.poster.web(), W.ASPECT_RATIO_2_3, r.updatedAt)
                }
            }
        }
        return out
    }

    /** The launcher loads the picture itself: a file of this app (logo packs) can't be read by it. */
    private fun String?.web() = this?.takeIf { it.startsWith("http://") || it.startsWith("https://") }

    @RequiresApi(26)
    private fun publish(cards: List<Card>) = try {
        val cr = context.contentResolver
        val have = HashMap<String, Pair<Long, Boolean>>() // key → row id, still shown (the user can remove a card from the row)
        cr.query(W.CONTENT_URI, arrayOf(W._ID, W.COLUMN_INTERNAL_PROVIDER_ID, W.COLUMN_BROWSABLE), null, null, null)?.use { c ->
            while (c.moveToNext()) have[c.getString(1).orEmpty()] = c.getLong(0) to (c.getInt(2) != 0)
        }
        have.forEach { (k, row) -> if (cards.none { it.key == k }) cr.delete(TvContract.buildWatchNextProgramUri(row.first), null, null) }
        cards.forEach { c ->
            val row = have[c.key]
            when {
                row == null -> cr.insert(W.CONTENT_URI, values(c))
                row.second -> cr.update(TvContract.buildWatchNextProgramUri(row.first), values(c), null, null)
                else -> Unit // removed by the user: left removed
            }
        }
        Log.i(TAG, "home screen row: ${cards.joinToString { it.key }}")
    } catch (e: Exception) { // no TV provider, or it refused (some launchers)
        Log.i(TAG, "home screen row not updated: $e")
    }

    @RequiresApi(26)
    private fun values(c: Card) = ContentValues().apply {
        put(W.COLUMN_INTERNAL_PROVIDER_ID, c.key)
        put(W.COLUMN_TYPE, c.type)
        put(W.COLUMN_WATCH_NEXT_TYPE, c.next)
        put(W.COLUMN_TITLE, c.title)
        c.poster?.let { put(W.COLUMN_POSTER_ART_URI, it); put(W.COLUMN_POSTER_ART_ASPECT_RATIO, c.ratio) }
        put(W.COLUMN_LAST_ENGAGEMENT_TIME_UTC_MILLIS, c.engaged)
        if (c.durationMs > 0) { put(W.COLUMN_LAST_PLAYBACK_POSITION_MILLIS, c.positionMs.toInt()); put(W.COLUMN_DURATION_MILLIS, c.durationMs.toInt()) }
        if (c.live) put(W.COLUMN_LIVE, 1)
        put(W.COLUMN_INTENT_URI, Intent(context, MainActivity::class.java).setAction(ACTION).putExtra(EXTRA, c.key)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK).toUri(Intent.URI_INTENT_SCHEME))
    }

    companion object {
        private const val TAG = "WatchNext"
        private const val MAX_VOD = 10
        const val ACTION = "org.imdtv.iptvtv.HOME_CARD"
        const val EXTRA = "card"
        const val LIVE = "live"

        /** A card's movie or series: (kind, id), or null. */
        fun vodTarget(key: String?): Pair<Kind, Long>? {
            val (k, id) = key?.split(':')?.takeIf { it.size == 2 } ?: return null
            return (runCatching { Kind.valueOf(k) }.getOrNull() ?: return null) to (id.toLongOrNull() ?: return null)
        }
    }
}
