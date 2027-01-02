package org.imdtv.iptvtv.data.repo

import org.imdtv.iptvtv.data.source.UiIOException
import org.imdtv.iptvtv.R
import android.util.Log
import androidx.room.withTransaction
import org.imdtv.iptvtv.data.db.ChannelFromProvider
import org.imdtv.iptvtv.data.db.MovieFromProvider
import org.imdtv.iptvtv.data.db.SeriesFromProvider
import org.imdtv.iptvtv.data.catalogue.detectCategory
import org.imdtv.iptvtv.data.catalogue.countryKey
import org.imdtv.iptvtv.data.catalogue.languageOf
import org.imdtv.iptvtv.data.catalogue.matchesLanguage
import org.imdtv.iptvtv.data.db.AppDatabase
import org.imdtv.iptvtv.data.db.CategoryEntity
import org.imdtv.iptvtv.data.db.insertRows
import org.imdtv.iptvtv.data.model.Category
import org.imdtv.iptvtv.data.model.Kind
import org.imdtv.iptvtv.data.source.LibraryPage
import org.imdtv.iptvtv.data.source.PlaylistSource
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope

data class SyncResult(
    val categories: Int,
    val channels: Int,
    val movies: Int,
    val series: Int,
    val newlyHidden: Int,
    /** Malformed source entries skipped (spec §7). */
    val skipped: Int = 0,
    /** A channel was added, changed or removed, so the guide has to be matched again. */
    val channelsChanged: Boolean = true,
) {
    fun summary() = "$categories categories, $channels channels, $movies movies, $series series, $newlyHidden hidden, $skipped skipped."
}

/** Where a sync is, for the loading screen; only what the importer knows ([total] null = not known yet). */
sealed interface SyncStage {
    data object Connecting : SyncStage
    data class Loading(val kind: Kind, val done: Int? = null, val total: Int? = null) : SyncStage
    /** [items] null: this playlist doesn't load that kind. */
    data class Loaded(val kind: Kind, val items: Int?) : SyncStage
}

/**
 * Writes a source's catalogue into Room (spec §4.2/§4.3): upsert by (providerId, remoteId), keep user
 * fields, delete what disappeared (with its favourites/progress), hide new categories matching a hide rule.
 * Everything is fetched before any write, so a network failure leaves the cached catalogue untouched.
 */
class CatalogueSync(
    private val db: AppDatabase,
    private val now: () -> Long = System::currentTimeMillis,
    /** "Match TV language": the language new categories must have to start shown, or null when off. */
    private val keepLanguage: suspend () -> String? = { null },
    /** Settings › Channels › Merge channels and Merge across, read at the end of each live sync. */
    private val mergeOptions: suspend () -> MergeOptions = { MergeOptions(on = false, across = false) },
) {
    companion object {
        /** remoteId of the synthetic per-kind category for items with no (known) category. */
        const val UNCATEGORISED = ""
    }


    /**
     * Kinds are fetched and written one after another to bound peak memory on low-RAM TV boxes.
     * Each kind is fully fetched before its transaction, so a failure keeps that kind's cached data.
     */
    /**
     * A kind [loads] says no to isn't fetched; it syncs as empty, which removes what was there. [loads] is asked again
     * at the end, so a kind switched off while this sync runs (before, during or after its turn) is removed too.
     */
    /** [kinds]: the others are left as they are, for a later sync. */
    /** [since] (epoch ms): media servers fetch only what changed since then, per library, when nothing was removed there. */
    suspend fun sync(providerId: Long, source: PlaylistSource, loads: suspend (Kind) -> Boolean = { true }, onProgress: (String) -> Unit = {},
                     onKind: (Kind) -> Unit = {}, since: Long? = null, kinds: Set<Kind> = Kind.entries.toSet(), onStage: (SyncStage) -> Unit = {}): SyncResult {
        // The first answer from the provider (its categories; an M3U's whole file) is the connection.
        var connected = false
        onStage(SyncStage.Connecting)
        suspend fun kind(k: Kind, categories: suspend () -> List<Category>, fetch: suspend (List<Category>) -> KindResult): KindResult {
            if (k !in kinds) { onStage(SyncStage.Loaded(k, null)); return KindResult(0, 0, 0) }
            onKind(k)
            if (!loads(k)) { clear(providerId, k); onStage(SyncStage.Loaded(k, null)); return KindResult(0, 0, 0) }
            if (connected) onStage(SyncStage.Loading(k))
            val timer = Timer(k)
            val cats = categories()
            if (!connected) { connected = true; onStage(SyncStage.Loading(k)) }
            return fetch(cats).also { onStage(SyncStage.Loaded(k, it.items)); timer.lap("done, ${it.items} items") }
        }
        var kept = false
        /**
         * [save]s a kind's whole list. A provider in trouble answers with an empty list, or can't be asked for some categories: what is
         * stored there isn't deleted for that. [empty]: nothing came; [keep]: categories whose stored titles stay anyway.
         */
        suspend fun whole(k: Kind, cats: List<Category>, empty: Boolean, keep: Set<String> = emptySet(), save: suspend (List<Category>, Set<String>) -> KindResult): KindResult {
            val stored = db.categoryDao().byRemoteIds(providerId, k).filter { it.remoteId != UNCATEGORISED }.map { Category(it.remoteId, it.name, k) }
            val unread = stored.filter { source.unread(k, it.remoteId) }
            if (empty && keep.isEmpty() && unread.isEmpty() && hasItems(providerId, k)) {
                Log.w("IptvCatalogue", "$k: the provider sent nothing, what is here stays")
                kept = true
                return KindResult(0, 0, 0)
            }
            return save(if (cats.isEmpty()) stored else (cats + unread).distinctBy { it.remoteId }, keep + unread.map { it.remoteId })
        }
        // English like the rest of the sync steps; counts tick per page / write chunk so a long sync visibly moves.
        fun n(i: Int) = "%,d".format(i)
        fun step(k: Kind, what: String, done: Int, total: Int?, savedSoFar: String) {
            onStage(SyncStage.Loading(k, done, total))
            onProgress("$what… ${n(done)}" + (total?.let { " of ${n(it)}" } ?: "") + (if (savedSoFar.isEmpty()) "" else " · $savedSoFar saved"))
        }
        // Counts titles as they come. On a playlist's first load they are saved early too: a big Stalker portal takes many minutes, and
        // nothing showed until its last page (Discord, 24-29 Dec). Nothing is removed by these; the whole list settles that at the end.
        var hiddenEarly = 0
        fun <T> arriving(count: (Int) -> Unit, save: suspend (List<T>) -> KindResult): suspend (List<T>) -> Unit {
            var n = 0; val held = ArrayList<T>()
            return { got -> n += got.size; count(n); held += got; if (since == null && held.size >= EARLY) { hiddenEarly += save(held.toList()).newlyHidden; held.clear() } }
        }
        onProgress("Downloading channels…")
        val live = kind(Kind.LIVE, source::liveCategories) { cats ->
            val channels = source.liveChannels()
            whole(Kind.LIVE, cats, channels.isEmpty()) { c, keep -> syncLive(providerId, c, channels, keep) { d, t -> step(Kind.LIVE, "Saving channels", d, t, "") } }
        }
        val liveSaved = if (live.items > 0) "${n(live.items)} channels" else ""
        onProgress("Downloading movies…" + if (liveSaved.isEmpty()) "" else " · $liveSaved saved")
        val vod = kind(Kind.MOVIE, source::vodCategories) { cats ->
            val lib = byLibrary(cats, { db.movieDao().byCategory(providerId) }, since, { it.remoteId }, { d, t -> step(Kind.MOVIE, "Downloading movies", d, t, liveSaved) }) { c, s, f -> source.moviesIn(c, s, f) }
            val movies = lib?.items ?: source.movies(arriving({ step(Kind.MOVIE, "Downloading movies", it, null, liveSaved) }) { syncMovies(providerId, cats, it, cats.mapTo(HashSet()) { c -> c.remoteId }) })
            whole(Kind.MOVIE, cats, movies.isEmpty(), lib?.keep.orEmpty()) { c, keep -> syncMovies(providerId, c, movies, keep) { d, t -> step(Kind.MOVIE, "Saving movies", d, t, liveSaved) } }
        }
        val vodSaved = listOf(liveSaved, if (vod.items > 0) "${n(vod.items)} movies" else "").filter { it.isNotEmpty() }.joinToString(", ")
        onProgress("Downloading series…" + if (vodSaved.isEmpty()) "" else " · $vodSaved saved")
        val ser = kind(Kind.SERIES, source::seriesCategories) { cats ->
            val lib = byLibrary(cats, { db.seriesDao().byCategory(providerId) }, since, { it.remoteId }, { d, t -> step(Kind.SERIES, "Downloading series", d, t, vodSaved) }) { c, s, f -> source.seriesIn(c, s, f) }
            val series = lib?.items ?: source.series(arriving({ step(Kind.SERIES, "Downloading series", it, null, vodSaved) }) { syncSeries(providerId, cats, it, cats.mapTo(HashSet()) { c -> c.remoteId }) })
            whole(Kind.SERIES, cats, series.isEmpty(), lib?.keep.orEmpty()) { c, keep -> syncSeries(providerId, c, series, keep) { d, t -> step(Kind.SERIES, "Saving series", d, t, vodSaved) } }
        }
        Kind.entries.forEach { if (!loads(it)) clear(providerId, it) } // switched off mid-sync; cheap when already empty
        if (kept && live.items + vod.items + ser.items == 0) throw UiIOException("The provider sent an empty playlist, so nothing was changed", R.string.set_b_empty_answer)
        return SyncResult(
            categories = live.categories + vod.categories + ser.categories,
            channels = live.items, movies = vod.items, series = ser.items,
            newlyHidden = live.newlyHidden + vod.newlyHidden + ser.newlyHidden + hiddenEarly,
            skipped = source.skipped(),
            channelsChanged = live.changed,
        )
    }

    /** For Send logs: how long each step of a sync took and how full the app's memory was after it. */
    private class Timer(private val kind: Kind) {
        private var last = System.nanoTime()
        fun lap(what: String) {
            val rt = Runtime.getRuntime(); val t = System.nanoTime()
            Log.i("IptvCatalogue", "$kind $what: ${(t - last) / 1_000_000} ms, memory ${(rt.totalMemory() - rt.freeMemory()) shr 20} of ${rt.maxMemory() shr 20} MB")
            last = t
        }
    }

    private suspend fun hasItems(providerId: Long, kind: Kind) = when (kind) {
        Kind.LIVE -> db.channelDao().count(providerId) > 0
        Kind.MOVIE -> db.movieDao().counts(providerId).isNotEmpty()
        Kind.SERIES -> db.seriesDao().counts(providerId).isNotEmpty()
    }

    /** Removes one kind of [providerId]'s catalogue (with its favourites/progress) without fetching anything. */
    suspend fun clear(providerId: Long, kind: Kind) {
        when (kind) {
            Kind.LIVE -> syncLive(providerId, emptyList(), emptyList())
            Kind.MOVIE -> syncMovies(providerId, emptyList(), emptyList())
            Kind.SERIES -> syncSeries(providerId, emptyList(), emptyList())
        }
    }

    /** Items with no category, or one the provider didn't list, go to a synthetic "Uncategorised" category. */
    private fun withUncategorised(cats: List<Category>, kind: Kind, itemCats: Sequence<String?>): Pair<List<Category>, (String?) -> String> {
        val known = cats.mapTo(HashSet()) { it.remoteId }
        val resolve = { r: String? -> if (r != null && r in known) r else UNCATEGORISED }
        val needed = itemCats.any { it == null || it !in known }
        return (if (needed) cats + Category(UNCATEGORISED, "Uncategorised", kind) else cats) to resolve
    }

    private data class KindResult(val categories: Int, val items: Int, val newlyHidden: Int, val changed: Boolean = false)
    private class Library<T>(val items: List<T>, val keep: Set<String>)

    /**
     * A media server's titles library by library (null when [cats] is empty or the source can't). With [since], a library
     * whose new titles plus the ones stored add up to its total had nothing removed: only its changes come back and its stored
     * titles stay ([Library.keep]); otherwise it's fetched whole. [progress] gets (titles so far, total when every library told).
     */
    private suspend fun <T> byLibrary(cats: List<Category>, stored: suspend () -> List<org.imdtv.iptvtv.data.db.CategoryItem>, since: Long?,
        id: (T) -> String, progress: (Int, Int?) -> Unit, fetch: suspend (String, Long?, (Int, Int?) -> Unit) -> LibraryPage<T>?): Library<T>? = coroutineScope {
        if (cats.isEmpty()) return@coroutineScope null
        val have = if (since == null) emptyMap() else stored().groupBy({ it.cat }, { it.remoteId }).mapValues { it.value.toHashSet() }
        val counts = java.util.concurrent.ConcurrentHashMap<String, Pair<Int, Int?>>()
        fun report(c: String): (Int, Int?) -> Unit = { done, total ->
            counts[c] = done to total
            val v = counts.values.toList()
            progress(v.sumOf { it.first }, if (v.size == cats.size && v.all { it.second != null }) v.sumOf { it.second!! } else null)
        }
        val libs = cats.map { c -> async {
            val p = fetch(c.remoteId, since, report(c.remoteId)) ?: return@async null
            val mine = have[c.remoteId].orEmpty()
            when {
                !p.changesOnly -> Library(p.items, emptySet())
                mine.size + p.items.count { id(it) !in mine } == p.total -> Library(p.items, setOf(c.remoteId))
                else -> Library(fetch(c.remoteId, null, report(c.remoteId))!!.items, emptySet()) // something was removed: the whole library
            }
        } }.awaitAll()
        if (libs.any { it == null }) null else Library(libs.flatMap { it!!.items }, libs.flatMapTo(HashSet()) { it!!.keep })
    }
    private data class CatResult(val idByRemote: Map<String, Long>, val newlyHidden: Int)

    private suspend fun syncCategories(providerId: Long, kind: Kind, incoming: List<Category>): CatResult {
        val dao = db.categoryDao()
        val hideRules = db.ruleDao().hideRules(providerId, kind).mapNotNull {
            runCatching { Regex(it.regex, RegexOption.IGNORE_CASE) }.getOrNull()
        }
        val existing = dao.byRemoteIds(providerId, kind).associateBy { it.remoteId }
        val language = keepLanguage()
        // Every kind's: films that load after the channels (Stalker) keep to the countries picked meanwhile. Not the ones now detected as another.
        val settled = dao.allKinds(providerId).filter { it.country != null && it.country == detectCategory(it.name) }
        val byCountry = settled.groupBy { countryKey(it.country) }
        val byLanguage = settled.groupBy { languageOf(it.country) }
        /** As its country is on the Languages & Countries page (else its language): off stays off, all on stays on; otherwise by the TV's language. */
        fun hides(country: String?): Boolean {
            if (country == null) return false
            val same = byCountry[countryKey(country)] ?: byLanguage[languageOf(country)].orEmpty()
            if (same.isNotEmpty() && same.all { it.hidden }) return true
            return language != null && !matchesLanguage(country, language) && (same.isEmpty() || same.any { it.hidden })
        }
        fun ruledOut(name: String) = hideRules.any { it.containsMatchIn(name) }
        var nextOrder = (existing.values.maxOfOrNull { it.sortOrder } ?: -1) + 1
        var newlyHidden = 0
        val unique = incoming.distinctBy { it.remoteId }
        val rows = unique.map { c ->
            existing[c.remoteId]?.let { e ->
                val country = detectCategory(c.name)
                // Newly detected as another language (a country added to the list, a renamed category): hide it like a new one.
                // A category whose detection didn't change keeps the user's own Shown/Hidden choice.
                // So does one that had no language until now, under the same name: an app update that knows more hid over a hundred categories in view.
                val nowForeign = language != null && country != e.country && !e.hidden && (e.country != null || c.name != e.name) && matchesLanguage(e.country, language) && !matchesLanguage(country, language) && hides(country)
                // And the other way: hidden as another language, now the TV's.
                val nowMine = language != null && country != null && country != e.country && e.hidden && !matchesLanguage(e.country, language) && matchesLanguage(country, language) && !ruledOut(c.name) && !hides(country)
                if (nowForeign) newlyHidden++
                e.copy(name = c.name, country = country, hidden = (e.hidden || nowForeign) && !nowMine)
            } ?: run {
                val country = detectCategory(c.name)
                val hidden = ruledOut(c.name) || hides(country)
                if (hidden) newlyHidden++
                CategoryEntity(providerId = providerId, kind = kind, remoteId = c.remoteId, name = c.name,
                    sortOrder = nextOrder++, hidden = hidden, country = country)
            }
        }
        dao.upsert(rows)
        dao.deleteMissing(providerId, kind, unique.map { it.remoteId })
        return CatResult(dao.byRemoteIds(providerId, kind).associate { it.remoteId to it.id }, newlyHidden)
    }

    /** The provider's items by id, the first of each. */
    private fun <T : Any> byId(items: List<T>, id: (T) -> String) = LinkedHashMap<String, T>(items.size * 4 / 3 + 1).also { m -> items.forEach { m.putIfAbsent(id(it), it) } }

    /** Every stored row, a page at a time, so the old list is never in memory beside the new one. */
    private suspend fun <S> eachStored(page: suspend (Long, Int) -> List<S>, id: (S) -> Long, each: (S) -> Unit) {
        var after = 0L
        while (true) {
            val l = page(after, PAGE)
            l.forEach(each)
            if (l.size < PAGE) return
            after = id(l.last())
        }
    }

    private suspend fun <T> insertNew(table: String, columns: List<String>, items: Collection<T>, saved: (Int) -> Unit, row: (T) -> Array<Any?>) {
        var done = 0
        for (l in items.asSequence().chunked(INSERT_CHUNK)) { db.insertRows(table, columns, l.map(row)); done += l.size; saved(done) }
    }

    // No transaction around a whole kind (46k channels, 185k movies): new rows go in chunks, rows the provider changed
    // get a provider-columns-only update, unchanged rows aren't written at all, so user writes never wait long.
    // [incoming] loses each item found stored; what's left is new.
    /** [keepCats]: categories whose stored channels not in [channels] stay (they couldn't be asked for). */
    private suspend fun syncLive(providerId: Long, cats: List<Category>, channels: List<org.imdtv.iptvtv.data.model.Channel>, keepCats: Set<String> = emptySet(), saved: (Int, Int) -> Unit = { _, _ -> }): KindResult {
        val timer = Timer(Kind.LIVE)
        val incoming = byId(channels) { it.remoteId }
        val total = incoming.size
        val (allCats, resolve) = withUncategorised(cats, Kind.LIVE, incoming.values.asSequence().map { it.categoryRemoteId })
        val c = db.withTransaction { syncCategories(providerId, Kind.LIVE, allCats) }
        val dao = db.channelDao()
        val keepIds = keepCats.mapNotNullTo(HashSet()) { c.idByRemote[it] }
        val changed = ArrayList<ChannelFromProvider>(); val gone = ArrayList<Long>(); var kept = 0
        eachStored({ after, n -> dao.stored(providerId, after, n) }, { it.row.id }) { (remoteId, movedFrom, old) ->
            val ch = incoming.remove(remoteId)
            if (ch == null) { if ((movedFrom ?: old.categoryId) in keepIds) kept++ else gone += old.id }
            else {
                // #211: one the user moved stays where they put it, until that category goes.
                val catId = old.categoryId?.takeIf { movedFrom != null } ?: c.idByRemote[resolve(ch.categoryRemoteId)]
                val n = ChannelFromProvider(old.id, ch.name, ch.logo, ch.number, ch.tvgId, ch.streamUrl, catId, ch.drm?.type, ch.drm?.key, ch.archiveDays, ch.catchupSource)
                if (n != old) changed += n
            }
        }
        timer.lap("compared, $total items")
        val fresh = incoming.size; val writes = fresh + changed.size
        insertNew("channel", listOf("providerId", "categoryId", "remoteId", "name", "logo", "number", "tvgId", "streamUrl", "drmType", "drmKey", "archiveDays", "catchupSource", "hidden"),
            incoming.values, { saved(it, writes) }) { ch ->
            arrayOf(providerId, c.idByRemote[resolve(ch.categoryRemoteId)], ch.remoteId, ch.name, ch.logo, ch.number, ch.tvgId, ch.streamUrl, ch.drm?.type, ch.drm?.key, ch.archiveDays, ch.catchupSource, 0)
        }
        changed.chunked(WRITE_CHUNK).forEachIndexed { i, it -> dao.updateFromProvider(it); saved(fresh + minOf((i + 1) * WRITE_CHUNK, changed.size), writes) }
        timer.lap("saved $fresh new, ${changed.size} changed")
        gone.chunked(SQL_DELETE_CHUNK).forEach { ids ->
            db.withTransaction { dao.unmergeFrom(ids); dao.deleteIds(ids); db.favouriteDao().deleteForItems(providerId, Kind.LIVE, ids) }
        }
        ChannelMerge.applyAuto(db, providerId, mergeOptions()) // new duplicates join, gone ones leave
        timer.lap("merged")
        return KindResult(c.idByRemote.size, total + kept, c.newlyHidden, changed = writes + gone.size > 0)
    }

    /** [keepCats]: categories whose stored titles not in [movies] stay (only their changes were fetched). */
    private suspend fun syncMovies(providerId: Long, cats: List<Category>, movies: List<org.imdtv.iptvtv.data.model.Movie>, keepCats: Set<String> = emptySet(),
                                   saved: (Int, Int) -> Unit = { _, _ -> }): KindResult {
        val timer = Timer(Kind.MOVIE)
        val incoming = byId(movies) { it.remoteId }
        val total = incoming.size
        val (allCats, resolve) = withUncategorised(cats, Kind.MOVIE, incoming.values.asSequence().map { it.categoryRemoteId })
        val c = db.withTransaction { syncCategories(providerId, Kind.MOVIE, allCats) }
        val dao = db.movieDao()
        val t = now()
        val keepIds = keepCats.mapNotNullTo(HashSet()) { c.idByRemote[it] }
        val changed = ArrayList<MovieFromProvider>(); val gone = ArrayList<Long>(); var kept = 0
        eachStored({ after, n -> dao.stored(providerId, after, n) }, { it.row.id }) { (remoteId, old) ->
            val m = incoming.remove(remoteId)
            if (m == null) { if (old.categoryId in keepIds) kept++ else gone += old.id }
            // The provider's date replaces when the app first saw it (all items of a fresh install share that).
            else MovieFromProvider(old.id, m.name, m.poster, m.year, m.rating, m.streamUrl, c.idByRemote[resolve(m.categoryRemoteId)], m.added ?: old.addedAt).let { n -> if (n != old) changed += n }
        }
        timer.lap("compared, $total items")
        val fresh = incoming.size; val writes = fresh + changed.size
        insertNew("movie", listOf("providerId", "categoryId", "remoteId", "name", "poster", "year", "rating", "streamUrl", "addedAt"), incoming.values, { saved(it, writes) }) { m ->
            arrayOf(providerId, c.idByRemote[resolve(m.categoryRemoteId)], m.remoteId, m.name, m.poster, m.year, m.rating, m.streamUrl, m.added ?: t)
        }
        changed.chunked(WRITE_CHUNK).forEachIndexed { i, it -> dao.updateFromProvider(it); saved(fresh + minOf((i + 1) * WRITE_CHUNK, changed.size), writes) }
        timer.lap("saved $fresh new, ${changed.size} changed")
        gone.chunked(SQL_DELETE_CHUNK).forEach { ids ->
            db.withTransaction {
                dao.deleteIds(ids)
                db.favouriteDao().deleteForItems(providerId, Kind.MOVIE, ids)
                db.progressDao().deleteForItems(providerId, Kind.MOVIE, ids)
            }
        }
        return KindResult(c.idByRemote.size, total + kept, c.newlyHidden)
    }

    private suspend fun syncSeries(providerId: Long, cats: List<Category>, series: List<org.imdtv.iptvtv.data.model.Series>, keepCats: Set<String> = emptySet(),
                                   saved: (Int, Int) -> Unit = { _, _ -> }): KindResult {
        val timer = Timer(Kind.SERIES)
        val incoming = byId(series) { it.remoteId }
        val total = incoming.size
        val (allCats, resolve) = withUncategorised(cats, Kind.SERIES, incoming.values.asSequence().map { it.categoryRemoteId })
        val c = db.withTransaction { syncCategories(providerId, Kind.SERIES, allCats) }
        val dao = db.seriesDao()
        val t = now()
        val keepIds = keepCats.mapNotNullTo(HashSet()) { c.idByRemote[it] }
        val changed = ArrayList<SeriesFromProvider>(); val gone = ArrayList<Long>(); var kept = 0
        eachStored({ after, n -> dao.stored(providerId, after, n) }, { it.row.id }) { (remoteId, old) ->
            val m = incoming.remove(remoteId)
            if (m == null) { if (old.categoryId in keepIds) kept++ else gone += old.id }
            // The provider's date replaces when the app first saw it (all items of a fresh install share that).
            else SeriesFromProvider(old.id, m.name, m.poster, m.year, m.rating, c.idByRemote[resolve(m.categoryRemoteId)], m.added ?: old.addedAt).let { n -> if (n != old) changed += n }
        }
        timer.lap("compared, $total items")
        val fresh = incoming.size; val writes = fresh + changed.size
        insertNew("series", listOf("providerId", "categoryId", "remoteId", "name", "poster", "year", "rating", "addedAt"), incoming.values, { saved(it, writes) }) { m ->
            arrayOf(providerId, c.idByRemote[resolve(m.categoryRemoteId)], m.remoteId, m.name, m.poster, m.year, m.rating, m.added ?: t)
        }
        changed.chunked(WRITE_CHUNK).forEachIndexed { i, it -> dao.updateFromProvider(it); saved(fresh + minOf((i + 1) * WRITE_CHUNK, changed.size), writes) }
        timer.lap("saved $fresh new, ${changed.size} changed")
        gone.chunked(SQL_DELETE_CHUNK).forEach { ids ->
            db.withTransaction {
                dao.deleteIds(ids)
                db.favouriteDao().deleteForItems(providerId, Kind.SERIES, ids)
                db.progressDao().deleteForItems(providerId, Kind.SERIES, ids) // series progress rows are keyed by the series id
            }
        }
        return KindResult(c.idByRemote.size, total + kept, c.newlyHidden)
    }
}

private const val EARLY = 500
private const val WRITE_CHUNK = 2_000
/** About half a second's writing on a TV box; each commit costs as much as a few thousand rows. */
private const val INSERT_CHUNK = 10_000
private const val PAGE = 2_000
private const val SQL_DELETE_CHUNK = 900 // SQLite's bound-variable limit
