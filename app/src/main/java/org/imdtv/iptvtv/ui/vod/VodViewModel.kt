package org.imdtv.iptvtv.ui.vod

import org.imdtv.iptvtv.data.repo.inPlaylistOrder
import org.imdtv.iptvtv.data.db.login
import org.imdtv.iptvtv.R

import android.app.Application
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.transformLatest
import org.imdtv.iptvtv.data.parental.parentalLocked
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.flow.takeWhile
import kotlinx.coroutines.flow.MutableStateFlow
import org.imdtv.iptvtv.data.catalogue.cleaned
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.plus
import kotlinx.coroutines.launch
import org.imdtv.iptvtv.IptvApp
import org.imdtv.iptvtv.data.db.CategoryEntity
import org.imdtv.iptvtv.data.db.FavouriteEntity
import org.imdtv.iptvtv.data.db.MovieEntity
import org.imdtv.iptvtv.data.db.ProgressEntity
import org.imdtv.iptvtv.data.db.ProviderEntity
import org.imdtv.iptvtv.data.db.ProviderType
import org.imdtv.iptvtv.data.db.SeriesEntity
import org.imdtv.iptvtv.data.model.Episode
import org.imdtv.iptvtv.data.model.Kind
import org.imdtv.iptvtv.data.source.PlaylistSource
import org.imdtv.iptvtv.ui.live.RailCategory

/** A movie or a series, as shown on posters and in the hero. */
data class VodItem(
    val id: Long, val kind: Kind, val remoteId: String, val name: String, val poster: String?,
    val year: Int?, val rating: Double?, val categoryId: Long?, val streamUrl: String?,
    /** Its playlist: Continue watching and Favourites show every playlist's. */
    val providerId: Long,
)

private val TITLE_TAG = Regex("^[\\[(|]?[A-Z0-9+]{2,5}[\\])|]?\\s*[-|:]\\s+")
private val TITLE_YEAR = Regex("[(\\[]((?:19|20)\\d{2})[)\\]]")

/** The first of each title: the same film from two playlists or categories ("EN - GoodFellas (1990)", "GoodFellas") shows once. Two years known and different = two films. */
internal fun oncePerTitle(items: List<VodItem>): List<VodItem> {
    val seen = HashMap<String, MutableList<Int?>>()
    return items.filter { i ->
        val title = org.imdtv.iptvtv.data.search.foldForSearch(i.name.replace(TITLE_TAG, "").replace(TITLE_YEAR, " ")).trim()
        val year = TITLE_YEAR.find(i.name)?.groupValues?.get(1)?.toInt() ?: i.year
        val years = seen.getOrPut(title) { ArrayList() }
        (title.isEmpty() || years.none { it == null || year == null || it == year }).also { if (it) years += year }
    }
}

/** Movies and series have their own tables, so ids repeat across the two kinds: key per-item caches by both. */
val VodItem.detailKey get() = kind to id

/** Fetched on demand from the provider (Xtream get_vod_info / get_series_info). */
data class VodDetail(
    val backdrop: String?, val plot: String?, val genre: String?, val director: String?, val cast: String?,
    val durationSecs: Int?, val episodes: List<Episode> = emptyList(), val height: Int? = null,
)

fun MovieEntity.item() = VodItem(id, Kind.MOVIE, remoteId, VodTitles.shown(name), poster, year, rating, categoryId, streamUrl, providerId)
fun SeriesEntity.item() = VodItem(id, Kind.SERIES, remoteId, VodTitles.shown(name), poster, year, rating, categoryId, null, providerId)

/** Settings › Movies & Series › Remove Title Prefixes; set by SettingsRepository.settings as it emits. */
object VodTitles {
    @Volatile var tidy = false
    // "TOP - ", "NF | ", "[EN] ", "|UK| ", and two-letter "UK: " only: a longer word before a colon is often the title ("TRON: Legacy", "CSI: Miami").
    private val TAG = Regex("^(?:[\\[(|]?[A-Z0-9+]{2,5}[\\])|]?\\s*[-|]\\s+|[A-Z]{2}:\\s*|[\\[(|][A-Z0-9+]{2,5}[\\])|]\\s*)")
    fun shown(name: String) = if (tidy) strip(name) else name
    /** At most two tags ("TOP - NF - Film"); the name as it was if nothing would be left. */
    fun strip(name: String) = name.replaceFirst(TAG, "").replaceFirst(TAG, "").ifBlank { name }
}

/** In-category matches: null for a blank query (normal view), else [search] of the scope (kind, category or null = all) after a 300 ms pause. */
@OptIn(kotlinx.coroutines.FlowPreview::class, ExperimentalCoroutinesApi::class)
fun vodMatches(query: kotlinx.coroutines.flow.Flow<String>, scope: kotlinx.coroutines.flow.Flow<Pair<Kind, Long?>>,
               version: kotlinx.coroutines.flow.Flow<Long> = flowOf(0L),
               search: suspend (Kind, Long?, String) -> List<VodItem>): kotlinx.coroutines.flow.Flow<List<VodItem>?> =
    combine(query, scope) { q, s -> q to s }
        .debounce { (q, _) -> if (org.imdtv.iptvtv.data.search.queryWords(q).isEmpty()) 0L else 300L }
        .distinctUntilChanged()
        .combine(version) { qs, _ -> qs } // a catalogue write re-runs the same query
        .mapLatest { (q, s) -> if (org.imdtv.iptvtv.data.search.queryWords(q).isEmpty()) null else search(s.first, s.second, q) }

/** A new kind or category starts with an empty search bar. */
suspend fun clearQueryOnScopeChange(scope: kotlinx.coroutines.flow.Flow<Pair<Kind, Long?>>, query: MutableStateFlow<String>) =
    scope.distinctUntilChanged().drop(1).collect { query.value = "" }

/** How far the latest play of [item] got (0–1), for a poster bar; null if never played or watched. [rows] newest first. */
fun progressFraction(item: VodItem, rows: List<ProgressEntity>): Float? =
    rows.firstOrNull { it.kind == item.kind && it.itemId == item.id }?.takeIf { !it.completed && it.durationMs > 0 }
        ?.let { (it.positionMs.toFloat() / it.durationMs).coerceIn(0f, 1f) }

/** The playlist Movies or Series shows: [active] if it has the kind ([filled]: the playlists that do), else the first that does; while none has any, the first that loads it. */
internal fun vodPlaylist(active: ProviderEntity?, ordered: List<ProviderEntity>, k: Kind, filled: List<Long>): ProviderEntity? {
    val loading = (listOfNotNull(active) + ordered.filter { it.enabled }).filter { it.loads(k) }
    return loading.firstOrNull { it.id in filled } ?: loading.firstOrNull() ?: active
}

@OptIn(ExperimentalCoroutinesApi::class)
class VodViewModel(private val app: Application) : AndroidViewModel(app) {
    private val c = (app as IptvApp).container
    val player get() = c.playerManager

    val kind = MutableStateFlow(Kind.MOVIE)
    /** The playlist in use; one with this tab's kind switched off, or none of it, gives way to the first that has it (#251: Live and films from two playlists). */
    private val provider: StateFlow<ProviderEntity?> = combine(c.providerRepository.activeProviderId,
        kind.flatMapLatest { k -> (if (k == Kind.MOVIE) c.db.providerDao().observeWithMovies() else c.db.providerDao().observeWithSeries()).distinctUntilChanged().map { k to it } }, c.db.providerDao().observeAll(), c.settings.settings.map { it.playlistOrder }.distinctUntilChanged()) { id, (k, filled), all, order -> vodPlaylist(all.find { it.id == id }, all.inPlaylistOrder(order), k, filled)
    }.distinctUntilChanged() // an edit applies at once
        .stateIn(viewModelScope, SharingStarted.Eagerly, null)

    // One source per provider row: Xtream checks credentials once per instance; an edited row gets a new one.
    private var source: Pair<ProviderEntity, PlaylistSource>? = null
    private fun source(p: ProviderEntity) = source?.takeIf { it.first == p }?.second
        ?: c.sourceFor(p).also { source = p to it }

    /** The playlist in use: the rail's section header for its categories. */
    val activeProvider: StateFlow<ProviderEntity?> get() = provider
    // Rows key on the id only: the provider row also changes on every sync and name clean-up edit.
    private val providerId = provider.filterNotNull().map { it.id }.distinctUntilChanged()

    private val categoryStrip = provider.map { org.imdtv.iptvtv.data.catalogue.parseStripList(it?.categoryStrip.orEmpty()) }.distinctUntilChanged()

    /** The playlist is updating and hasn't finished this tab's kind yet (it is loaded, and kinds sync in order). */
    val updating: StateFlow<Boolean> = combine(provider, c.providerRepository.syncing, kind) { p, s, k ->
        p != null && p.loads(k) && (s[p.id]?.let { it.ordinal <= k.ordinal } ?: false)
    }.stateIn(viewModelScope, SharingStarted.Eagerly, false)

    /** Every progress row of the playlists in use (movies and episodes; small), newest first. Item ids are unique across playlists. */
    val progress: StateFlow<List<ProgressEntity>> = providerId.flatMapLatest { c.db.progressDao().observeShown(it) }
        .stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    /** Movies left part-way, and series with an episode in progress or one watched in the last 30 days (the next is due). */
    val continueWatching: StateFlow<List<VodItem>> = combine(progress, kind) { rows, k -> rows to k }
        .mapLatest { (rows, k) -> continueItems(k, rows) }.stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    /** Celestial Q's Home: one kind's Continue watching, whichever tab was last open. */
    fun continueWatchingOf(k: Kind): kotlinx.coroutines.flow.Flow<List<VodItem>> = progress.mapLatest { continueItems(k, it) }

    private suspend fun continueItems(k: Kind, rows: List<ProgressEntity>): List<VodItem> {
        val recent = System.currentTimeMillis() - 30L * 24 * 3600_000
        return items(k, rows.filter { it.kind == k }.distinctBy { it.itemId } // newest row per movie/series
            .filter { !it.completed || (k == Kind.SERIES && it.updatedAt > recent) }.map { it.itemId }).let(::oncePerTitle)
    }

    /** Automatic library and Trending: genre id → item ids, and the trending ids, for this tab's kind (worked out off the main thread). */
    private data class Auto(val kind: Kind? = null, val genres: Map<Int, List<Long>> = emptyMap(), val trending: List<Long> = emptyList())
    /** The index only once it is for this tab's kind: just after a tab switch it can still be the other tab's. */
    private fun autoFor(k: Kind) = auto.value.takeIf { it.kind == k } ?: Auto()
    private val autoSeen = java.util.concurrent.ConcurrentHashMap<Triple<Long?, Kind, List<Boolean>>, Auto>()
    private val auto: StateFlow<Auto> = combine(providerId, kind, c.settings.settings.map { listOf(it.vodAutoLibrary, it.vodAutoLibraryAll, it.vodTrending, it.tmdbKey.isNotBlank()) }.distinctUntilChanged(),
        c.autoLibrary.version.lessAndLess(), c.autoLibrary.trending) { p, k, s, _, tr -> Triple(p, k, s) to tr }
        .transformLatest { (pks, tr) -> val (p, k, s) = pks; val (library, all, trending, hasKey) = s
            if (!hasKey || !(library || trending)) { emit(Auto()); return@transformLatest }
            // Building the index takes seconds on a slow box: the tab's last one shows at once, the fresh one follows.
            autoSeen[pks]?.let { emit(it) }
            emit(kotlinx.coroutines.withContext(LibraryWork) {
                val ids = c.providerRepository.inUse(p, k) // Trending always looks in every playlist in use
                val series = k == Kind.SERIES
                val t0 = android.os.SystemClock.elapsedRealtime()
                val rows = if (series) c.db.seriesDao().titles(ids) else c.db.movieDao().titles(ids)
                val t1 = android.os.SystemClock.elapsedRealtime()
                val known = if (library) c.db.tmdbTitleDao().all().associateBy { it.key } else emptyMap()
                val t2 = android.os.SystemClock.elapsedRealtime()
                val live = Iterable { rows.asSequence().onEach { ensureActive() }.iterator() } // left for the other tab: stops at once, that one waits for this thread
                val genres = if (library) genreIndex(if (all) live else live.filter { it.providerId == p }, known, series) else emptyMap()
                Auto(k, genres, if (trending) trendingIds(live, tr[k].orEmpty(), series) else emptyList()).also {
                    autoSeen[pks] = it
                    android.util.Log.i("IptvTmdb", "$k categories from ${rows.size} titles and ${known.size} of TMDB: read ${t1 - t0} + ${t2 - t1} ms, worked out ${android.os.SystemClock.elapsedRealtime() - t2} ms")
                }
            })
        }.stateIn(viewModelScope, SharingStarted.Eagerly, Auto())

    // Fills the TMDB cache in the background (does nothing without a key, or with both switches off, or while a run goes).
    init { viewModelScope.launch { val s = c.settings.settings.first(); c.autoLibrary.start(c.background + LibraryWork, s.tmdbKey, s.vodAutoLibrary, s.vodTrending) } }

    val favourites: StateFlow<List<VodItem>> = combine(providerId, kind) { p, k -> p to k }
        .flatMapLatest { (p, k) -> c.settings.settings.map { it.favouritesPerPlaylist }.distinctUntilChanged().flatMapLatest { own -> if (own) c.db.favouriteDao().observe(p, k) else c.db.favouriteDao().observeShown(p, k) } }
        .mapLatest { favs -> items(kind.value, favs.map(FavouriteEntity::itemId)) }
        .stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    val details = MutableStateFlow<Map<Pair<Kind, Long>, VodDetail>>(emptyMap())
    private val askedEpisodes = HashSet<Long>()
    /** #273: Favourites still to watch; a finished series comes back when it has an episode not watched. */
    val unwatchedFavourites: StateFlow<List<VodItem>> = combine(c.settings.settings.map { it.vodUnwatchedFavs }.distinctUntilChanged(), favourites, progress, details) { on, favs, rows, d ->
        if (!on) return@combine emptyList()
        val seen = rows.filter { it.completed }.groupBy({ it.kind to it.itemId }, { it.episode })
        val (todo, done) = favs.partition { f -> unwatched(f.kind, seen[f.detailKey].orEmpty().toSet(), d[f.detailKey]?.episodes?.map { it.remoteId }) }
        // A series that looks finished: ask once whether it has new episodes. shortcut: the first 20, so a long list doesn't flood the provider.
        done.filter { it.kind == Kind.SERIES && it.detailKey !in d }.take(20).filter { askedEpisodes.add(it.id) }.forEach(::loadDetail)
        todo
    }.distinctUntilChanged().stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    /** Trakt › the watchlist's titles the playlists have, both kinds; looked for again when the catalogue changes. */
    private val watchlist: StateFlow<List<VodItem>> = combine(providerId, c.trakt.watchlist, c.search.version.debounce(2_000).onStart { emit(0) }) { _, l, _ -> l } // an update writes many times
        .mapLatest { if (it.isEmpty()) emptyList() else c.titleFinder.find(it) }.stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    val categories: StateFlow<List<RailCategory>> = combine(providerId, kind) { p, k -> p to k }
        .flatMapLatest { (p, k) ->
            val counts = if (k == Kind.MOVIE) c.db.movieDao().observeCounts(p) else c.db.seriesDao().observeCounts(p)
            combine(c.db.categoryDao().observeVisible(p, k), counts, categoryStrip, continueWatching, c.settings.settings.map { it.vodRecentlyAdded }.distinctUntilChanged()) { cats, n, strip, cont, recent ->
                val byId = n.associate { it.categoryId to it.n }
                val shown = cats.map { RailCategory(it.cleaned(strip), byId[it.id] ?: 0) }.filter { it.count > 0 }
                // Continue watching is a category too, so every theme's rows, rails and lists show it first.
                listOfNotNull(cont.takeIf { it.isNotEmpty() }?.let { RailCategory(CategoryEntity(CONTINUE_ID, p, k, "", app.getString(R.string.vod_continue_watching)), it.size) },
                    // #201: the newest titles of every shown category.
                    shown.takeIf { recent && it.isNotEmpty() }?.let { l -> RailCategory(CategoryEntity(RECENT_ID, p, k, "", app.getString(R.string.vod_recently_added)), minOf(l.sumOf { it.count }, GRID_LIMIT)) }) + shown
            }.let { base -> combine(base, auto, c.autoLibrary.genreNames, unwatchedFavourites, watchlist) { l, a0, names, unseen, wanted -> val a = a0.takeIf { it.kind == k } ?: Auto()
                // Trending, then the genres A–Z, after Continue watching and Recently added.
                val extra = listOfNotNull(unseen.filter { it.kind == k }.takeIf { it.isNotEmpty() }?.let { RailCategory(CategoryEntity(UNWATCHED_ID, p, k, "", app.getString(R.string.vod_unwatched_favs)), it.size) },
                    wanted.count { it.kind == k }.takeIf { it > 0 }?.let { RailCategory(CategoryEntity(WATCHLIST_ID, p, k, "", app.getString(R.string.vod_trakt_watchlist)), it) },
                    a.trending.takeIf { it.isNotEmpty() }?.let { RailCategory(CategoryEntity(TRENDING_ID, p, k, "", app.getString(R.string.vod_trending)), it.size) }) +
                    a.genres.mapNotNull { (g, ids) -> names[k]?.get(g)?.let { n -> RailCategory(CategoryEntity(GENRE_BASE - g, p, k, "", n), ids.size) } }.sortedBy { it.category.name }
                val at = l.indexOfFirst { it.category.id >= 0 }.let { if (it < 0) l.size else it }
                l.take(at) + extra + l.drop(at)
            } }.let { base -> combine(base, favourites, c.settings.settings.map { it.continueFirst }.distinctUntilChanged()) { l, all, contFirst ->
                // Favourites tops the list, as in Live, also with All as One List on (Reddit, 29 Dec); #247: Continue watching above it.
                val favs = all.filter { it.kind == k }.takeIf { it.isNotEmpty() }?.let { RailCategory(CategoryEntity(FAVOURITES_ID, p, k, "", app.getString(R.string.vod_favourites_row)), it.size) }
                val at = if (contFirst && l.firstOrNull()?.category?.id == CONTINUE_ID) 1 else 0
                l.take(at) + listOfNotNull(favs) + l.drop(at)
            } }
        }.stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    val settings: StateFlow<org.imdtv.iptvtv.data.settings.AppSettings> = c.settings.settings.stateIn(viewModelScope, SharingStarted.Eagerly, org.imdtv.iptvtv.data.settings.AppSettings())

    /** Category shown as a full poster grid (picked from the rail); null = home rows. */
    val gridCategory = MutableStateFlow<CategoryEntity?>(null)

    /** The rail's sections for the other playlists (this tab's kind on), and which are opened (this session only). */
    val otherPlaylists: StateFlow<List<org.imdtv.iptvtv.data.repo.OtherPlaylist>> =
        org.imdtv.iptvtv.data.repo.otherPlaylists(c.db, provider.map { it?.id }.distinctUntilChanged(), kind, c.settings.settings.map { it.playlistOrder }.distinctUntilChanged())
            .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), emptyList()) // only while a rail shows: counts re-run on every sync write
    val expandedPlaylists = MutableStateFlow<Set<Long>>(emptySet())
    private var pendingGrid: CategoryEntity? = null

    /** Opens [cat]'s grid once its playlist (being switched to) has loaded its categories. */
    fun openAfterSwitch(cat: CategoryEntity) { pendingGrid = cat; gridCategory.value = null; focused.value = null }

    private val noLive = c.db.providerDao().observeNoLive().stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())
    private var serverGrid: Long? = null // the media-server grid openOther opened, kept when the rail's categories change
    /**
     * OK on another playlist's category. A media server's grid (or that of a playlist without live channels, #251) opens right here: switching to it made it the active
     * playlist, which emptied Live TV and moved the open-source guide sync onto it (Reddit / Thomson report, 0.7.0).
     * True = the caller switches to that playlist (IPTV playlists, as before).
     */
    fun openOther(cat: CategoryEntity): Boolean {
        if (otherPlaylists.value.find { it.provider.id == cat.providerId }?.provider?.let { it.type.mediaServer || it.id in noLive.value } != true) {
            openAfterSwitch(cat); return true
        }
        serverGrid = cat.id; gridCategory.value = cat; focused.value = null
        return false
    }
    /** #134: All shows one grid (Settings › Movies & Series › All as one list). */
    val allOneList: StateFlow<Boolean> = c.settings.settings.map { it.vodAllOneList }.distinctUntilChanged().stateIn(viewModelScope, SharingStarted.Eagerly, false)
    val grid: StateFlow<List<VodItem>> = combine(gridCategory, allOneList, categories) { cat, one, cats -> Triple(cat, one, cats) }
        .flatMapLatest { (cat, one, cats) -> if (cat?.id == CONTINUE_ID) continueWatching else if (cat?.id == FAVOURITES_ID) favourites else if (cat?.id == UNWATCHED_ID) unwatchedFavourites
            // Every playlist in use, as the rows show: with this one alone the tab was empty while the films were in another (Discord, 30 Dec).
            else otherPlaylists.map { l -> if (cat == null && one) listOfNotNull(provider.value?.id) + l.map { it.provider.id } else emptyList() }.distinctUntilChanged().flatMapLatest { all -> kotlinx.coroutines.flow.flow {
            // The first screens at once, then all of it: a media server's library is one category, and stopped at 600 (Discord, 24 Dec).
            for (limit in listOf(GRID_LIMIT, GRID_MAX)) {
                val l = cat?.let { inCategory(it.id, limit) } ?: shownIn(all, limit)
                emit(l)
                if (l.size < limit) break
            }
        } } }
        .stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    /** The in-category search bar's text; [matches] null = no query, show the normal rows/grid. */
    val query = MutableStateFlow("")
    private val searchScope = combine(kind, gridCategory) { k, g -> k to g?.id }
    val matches: StateFlow<List<VodItem>?> = vodMatches(query, searchScope, c.search.version) { k, cat, q ->
        val p = provider.value ?: return@vodMatches emptyList()
        // All searches every playlist in use (this one's matches first); a category, only its own playlist.
        if (cat == null) inUse(k).flatMap { c.search.inCategory(it, k, null, q) }
        else c.search.inCategory(gridCategory.value?.takeIf { it.id == cat }?.providerId ?: p.id, k, cat.takeIf { it >= 0 }, q)
    }.stateIn(viewModelScope, SharingStarted.Eagerly, null)

    private suspend fun inUse(k: Kind): List<Long> = provider.value?.id?.let { c.providerRepository.inUse(it, k) } ?: emptyList()

    /** Media servers' own part-watched titles into Continue watching (each at most every 5 min). */
    fun refreshResume() { c.background.launch { c.trakt.sync() }; viewModelScope.launch { inUse(kind.value).forEach { c.providerRepository.importResume(it) } } }

    fun warmSearch() { viewModelScope.launch { inUse(kind.value).forEach { c.search.warm(it, emptyList(), listOf(kind.value)) } } }

    val focused = MutableStateFlow<VodItem?>(null)
    /** #55: the title opened from the rows/grid, so Back lands on it (the screen is rebuilt after the detail page). */
    data class Reopen(val kind: Kind, val gridId: Long?, val row: Any?, val index: Int, val listIndex: Int, val listOffset: Int)
    var reopen: Reopen? = null
    /** Add-ons › TMDB: scores by [detailKey], looked up when a detail page opens. */
    val tmdb = MutableStateFlow<Map<Pair<Kind, Long>, Double>>(emptyMap())

    /** Add-ons › TMDB: a series' episodes by (series, season), then number. */
    val tmdbEpisodes = MutableStateFlow<Map<Pair<Long, Int>, Map<Int, org.imdtv.iptvtv.data.addons.TmdbEpisode>>>(emptyMap())

    fun loadTmdbSeason(item: VodItem, season: Int) {
        if (tmdbEpisodes.value[item.id to season].orEmpty().isNotEmpty()) return
        viewModelScope.launch {
            val s = c.settings.settings.first()
            if (!s.tmdbOn) return@launch
            val eps = c.tmdb.season(s.tmdbKey, item.name, item.year, season, java.util.Locale.getDefault().language)
            tmdbEpisodes.value += (item.id to season) to eps
        }
    }

    /** #280: cast, crew and title logo; what of it the page itself shows is Cast & Title Logos' choice. */
    val tmdbDetails = MutableStateFlow<Map<Pair<Kind, Long>, org.imdtv.iptvtv.data.addons.TmdbDetails>>(emptyMap())
    fun loadTmdbDetails(item: VodItem) {
        if (tmdbDetails.value.containsKey(item.detailKey)) return
        viewModelScope.launch {
            val s = c.settings.settings.first()
            if (!s.tmdbOn) return@launch
            c.tmdb.details(s.tmdbKey, item.kind == Kind.SERIES, item.name, item.year, java.util.Locale.getDefault().language)?.let { tmdbDetails.value += item.detailKey to it }
        }
    }

    /** TMDB's recommendations the playlists have, by the title they're for; looked up with its details. */
    val similar = MutableStateFlow<Map<Pair<Kind, Long>, List<VodItem>>>(emptyMap())
    fun loadSimilar(item: VodItem) {
        if (similar.value.containsKey(item.detailKey)) return
        viewModelScope.launch {
            val s = c.settings.settings.first()
            if (!s.tmdbOn || s.tmdbKey.isBlank()) return@launch
            val found = c.titleFinder.find(c.tmdb.recommended(s.tmdbKey, item.kind == Kind.SERIES, item.name, item.year)).filter { it.detailKey != item.detailKey }
            similar.value += item.detailKey to found
        }
    }

    /** The list open over a title's page: an actor's titles, or ones like it. [items] null = looking; [at]: the one opened last, focused again. */
    data class TitleList(val name: String, val items: List<VodItem>?, val at: Int = 0)
    /** By the title whose page it is over, so Back from one of its films finds it as it was. */
    val lists = MutableStateFlow<Map<Pair<Kind, Long>, TitleList>>(emptyMap())
    /** The Starring pages open, with the person opened last: focused again when their titles close. */
    val starring = MutableStateFlow<Map<Pair<Kind, Long>, Int>>(emptyMap())
    fun openActor(item: VodItem, actor: org.imdtv.iptvtv.data.addons.TmdbActor) {
        val id = actor.id ?: return
        lists.value += item.detailKey to TitleList(actor.name, null)
        viewModelScope.launch {
            val found = c.titleFinder.find(c.tmdb.personTitles(c.settings.settings.first().tmdbKey, id, produced = actor.jobs.any { it != org.imdtv.iptvtv.data.addons.TmdbJob.DIRECTOR }))
            lists.value[item.detailKey]?.takeIf { it.name == actor.name }?.let { lists.value += item.detailKey to it.copy(items = found) }
        }
    }

    fun loadTmdb(item: VodItem) {
        if (tmdb.value.containsKey(item.detailKey)) return
        viewModelScope.launch {
            val s = c.settings.settings.first()
            if (!s.tmdbOn) return@launch
            c.tmdb.score(s.tmdbKey, item.kind == Kind.SERIES, item.name, item.year)?.let { tmdb.value += item.detailKey to it }
        }
    }

    init {
        viewModelScope.launch { clearQueryOnScopeChange(searchScope, query) }
        // Leave a grid whose category vanished or belongs to a previously active provider.
        viewModelScope.launch {
            categories.collect { list ->
                pendingGrid?.let { p -> list.find { it.category.id == p.id }?.let { gridCategory.value = it.category; pendingGrid = null } }
                // shortcut: a media server's grid (openOther) stays open even if that server is removed meanwhile; check otherPlaylists if that bites.
                gridCategory.value?.let { g -> if (g.id != serverGrid && list.none { it.category.id == g.id }) gridCategory.value = null }
            }
        }
    }

    fun setKind(k: Kind) {
        if (kind.value == k) return
        kind.value = k
        gridCategory.value = null
        focused.value = null
    }

    suspend fun inCategory(categoryId: Long, limit: Int = ROW_LIMIT): List<VodItem> {
        if (categoryId == CONTINUE_ID) return continueWatching.value.take(limit)
        if (categoryId == FAVOURITES_ID) return favourites.value.take(limit)
        if (categoryId == UNWATCHED_ID) return unwatchedFavourites.value.take(limit)
        if (categoryId == WATCHLIST_ID) return watchlist.value.filter { it.kind == kind.value }.take(limit)
        if (categoryId == TRENDING_ID) return items(kind.value, autoFor(kind.value).trending.take(limit))
        if (categoryId <= GENRE_BASE) return items(kind.value, autoFor(kind.value).genres[(GENRE_BASE - categoryId).toInt()].orEmpty().take(limit))
        if (categoryId == RECENT_ID) return inCategories(categories.value.map { it.category.id }.filter { it >= 0 }, minOf(limit, GRID_LIMIT), "ADDED")
        val sort = c.settings.settings.first().vodSort.name // Settings › Movies & Series › Sort by
        return if (kind.value == Kind.MOVIE) c.db.movieDao().inCategory(categoryId, limit, sort).map { it.item() }
        else c.db.seriesDao().inCategory(categoryId, limit, sort).map { it.item() }
    }

    private suspend fun shownIn(playlists: List<Long>, limit: Int): List<VodItem> {
        if (playlists.isEmpty()) return emptyList()
        val by = c.settings.settings.first().vodSort.name
        return if (kind.value == Kind.MOVIE) c.db.movieDao().shownIn(playlists, limit, by).map { it.item() } else c.db.seriesDao().shownIn(playlists, limit, by).map { it.item() }
    }

    private suspend fun inCategories(ids: List<Long>, limit: Int = GRID_LIMIT, sort: String? = null): List<VodItem> {
        if (ids.isEmpty()) return emptyList()
        val by = sort ?: c.settings.settings.first().vodSort.name
        return if (kind.value == Kind.MOVIE) c.db.movieDao().inCategories(ids, limit, by).map { it.item() }
        else c.db.seriesDao().inCategories(ids, limit, by).map { it.item() }
    }

    private suspend fun items(k: Kind, ids: List<Long>): List<VodItem> {
        if (ids.isEmpty()) return emptyList()
        val byId = if (k == Kind.MOVIE) c.db.movieDao().byIds(ids).associate { it.id to it.item() }
        else c.db.seriesDao().byIds(ids).associate { it.id to it.item() }
        return ids.mapNotNull { byId[it] }
    }

    /** Loads plot/backdrop/episodes once per item; failures are logged and leave the hero without them. */
    fun loadDetail(item: VodItem) {
        if (details.value.containsKey(item.detailKey)) return
        viewModelScope.launch {
            val p = providerOf(item) ?: return@launch
            // M3U has no movie details, and asking would download and hold the whole playlist; Stalker has no detail call.
            if (item.kind == Kind.MOVIE && p.type != ProviderType.XTREAM && !p.type.mediaServer) return@launch
            runCatching {
                if (item.kind == Kind.MOVIE) source(p).movieDetail(item.remoteId).let {
                    VodDetail(it.backdrop, it.plot, it.genre, it.director, it.cast, it.durationSecs, height = it.height)
                } else source(p).seriesDetail(item.remoteId).let {
                    VodDetail(it.backdrop, it.plot, it.genre, null, null, null, it.episodes)
                }
            }.onSuccess { d -> details.value = details.value + (item.detailKey to d)
                    if (item.kind == Kind.SERIES) c.trakt.opened(item.id, item.providerId, item.name, item.year, d.episodes) }
                .onFailure { Log.w("IptvVod", "Detail failed for ${item.name}", it) }
        }
    }

    /** The item's own playlist (another one's, from Continue watching or Favourites). */
    private suspend fun providerOf(item: VodItem): ProviderEntity? =
        provider.value?.takeIf { it.id == item.providerId } ?: c.db.providerDao().get(item.providerId)

    fun toggleFavourite(item: VodItem) {
        viewModelScope.launch {
            if (favourites.value.any { it.id == item.id }) c.db.favouriteDao().remove(item.providerId, item.kind, item.id)
            else c.db.favouriteDao().add(FavouriteEntity(item.providerId, item.kind, item.id, System.currentTimeMillis()))
        }
    }

    /** This movie's progress row, or one of this series' episodes ([episode] = its remoteId). */
    fun progressOf(item: VodItem, episode: String = ""): ProgressEntity? =
        progress.value.find { it.kind == item.kind && it.itemId == item.id && it.episode == episode }

    /** Takes [item] out of Continue watching: forgets where it (a series: every episode of it) was left; a media server is told too, or it came back from there. */
    // shortcut: a box synced with this one that also played it brings it back; carry removals in the sync if people report it.
    fun removeFromContinue(item: VodItem) {
        val rows = progress.value.filter { it.kind == item.kind && it.itemId == item.id }
        viewModelScope.launch {
            c.db.progressDao().deleteForItems(item.providerId, item.kind, listOf(item.id))
            c.trakt.unwatched(rows) // else its next update marks them again, and the series is back
            rows.filter { !it.completed }.forEach { c.providerRepository.reportProgress(it.copy(positionMs = 0)) }
        }
    }

    /** Mark watched (Play then starts over) or unwatched (forgets the position too). */
    fun setWatched(item: VodItem, watched: Boolean, episode: String = "") {
        viewModelScope.launch {
            val row = ProgressEntity(item.providerId, item.kind, item.id, 0, progressOf(item, episode)?.durationMs ?: 0,
                System.currentTimeMillis(), completed = watched, episode = episode)
            if (watched) c.db.progressDao().upsert(row) else c.db.progressDao().delete(item.providerId, item.kind, item.id, episode)
            c.providerRepository.reportProgress(row) // unwatched: position 0, not completed = the server forgets it too
            if (watched) c.trakt.watched(row) else c.trakt.unwatched(listOf(row))
        }
    }

    /** [eps] (in order) marked watched together; the last one counts as watched last, so the one after it is next. */
    fun setWatched(item: VodItem, eps: List<org.imdtv.iptvtv.data.model.Episode>) = c.background.launch {
        val at = System.currentTimeMillis() - eps.size
        val rows = eps.filter { progressOf(item, it.remoteId)?.completed != true || it == eps.last() }.mapIndexed { i, e ->
            ProgressEntity(item.providerId, item.kind, item.id, 0, progressOf(item, e.remoteId)?.durationMs ?: 0, at + i, completed = true, episode = e.remoteId) }
        rows.forEach { c.db.progressDao().upsert(it) }
        rows.forEach { c.providerRepository.reportProgress(it); c.trakt.watched(it) } // slow: a server call or two each
    }

    // shortcut: learned heights live in a small prefs file, not Room; move them to the DB if the list grows large.
    private val heightPrefs = app.getSharedPreferences("vod_heights", android.content.Context.MODE_PRIVATE)
    private fun heightKey(item: VodItem) = "${item.providerId}:${item.kind}:${item.remoteId}"
    /** Heights read from streams as they played (B1), so the detail page can show them next time. */
    val learnedHeights = MutableStateFlow<Map<String, Int>>(emptyMap())
    init {
        viewModelScope.launch(kotlinx.coroutines.Dispatchers.IO) { // a file read: off the main thread
            learnedHeights.value = heightPrefs.all.mapNotNull { (k, v) -> (v as? Int)?.let { k to it } }.toMap() + learnedHeights.value
        }
    }
    fun learnedHeight(item: VodItem): Int? = learnedHeights.value[heightKey(item)]
    private var learn: kotlinx.coroutines.Job? = null
    /** #71: the link playing and where its intro is. */
    val intro = MutableStateFlow<Pair<String, List<org.imdtv.iptvtv.data.addons.SkipPart>>?>(null)
    private var introJob: kotlinx.coroutines.Job? = null
    /** The episode started last: its link, series and remoteId. */
    private var playing: Triple<String, VodItem, String>? = null

    /** #71: the episode at [url] ended: starts the one after it and returns (series, episode); null = off, the last one, or not an episode. */
    /** [pressed]: the Next episode button, which works with Auto-play off too. */
    fun playNext(url: String, pressed: Boolean = false): Pair<VodItem, org.imdtv.iptvtv.data.model.Episode>? {
        if (!pressed && (!autoplayNext.value || url == stayedOn)) return null
        val (_, item, id) = playing?.takeIf { it.first == url } ?: return null
        val next = nextAfter(url) ?: return null
        stayedOn = null
        c.watchProgress.save() // the one that ended counts as watched before the player moves on
        play(next.streamUrl, item, next.remoteId)
        return item to next
    }

    /** The episode after the one playing from [url]; null = the last one, or not an episode. */
    fun nextAfter(url: String?): org.imdtv.iptvtv.data.model.Episode? = playing?.takeIf { it.first == url }
        ?.let { (_, item, id) -> org.imdtv.iptvtv.player.episodeAfter(details.value[item.detailKey]?.episodes.orEmpty(), id) }

    /** Back on the Next episode button: this episode ends without starting the next. */
    fun stayOn(url: String) { stayedOn = url }
    private var stayedOn: String? = null

    val autoplayNext = c.settings.settings.map { it.autoplayNext }.stateIn(viewModelScope, SharingStarted.Eagerly, false)

    /**
     * Plays [url] from [startMs]; for [item] (the movie, or the series [episode] belongs to: its remoteId) remembers
     * the picture height once known, and where it's left (see WatchProgress). [external]: the title, to open it in another
     * player app instead (its position isn't known afterwards, so nothing is remembered).
     */
    /** False: its category is locked and the PIN wasn't given. */
    private suspend fun unlocked(item: VodItem): Boolean {
        val cat = item.categoryId ?: return true
        val locked = c.settings.settings.first().let { s -> s.parentalOn && s.parentalLocked(c.db.categoryDao().get(cat)?.parentalLock == true, null) }
        return c.parental.allow(locked, "v${item.kind}${item.id}", Long.MAX_VALUE, ask = true)
    }

    /** #257: whether [url] can be saved: not a share's own files, nor an add-on's links (looked up at each play). */
    /** Add to Multi-Watch: a film or episode ([url]) as a tile, from where it was left. */
    fun tile(item: VodItem, title: String, url: String, episode: String = "") = org.imdtv.iptvtv.ui.live.vodTile(item, title, url, episode)
    fun canDownload(url: String) = url.startsWith("http") || org.imdtv.iptvtv.data.source.isStalkerLink(url)
    fun download(item: VodItem, title: String, url: String, plot: String?) { viewModelScope.launch {
        val p = providerOf(item) ?: return@launch
        if (unlocked(item)) c.recordings.download(p.id, if (item.kind == Kind.SERIES) item.name else p.name, title, plot, item.poster, url)
    } }

    /** #292: a film from its poster, from where it was left. */
    fun playExternally(film: VodItem) = film.streamUrl?.let { url ->
        play(url, film, startMs = org.imdtv.iptvtv.player.resumeAt(progress.value.find { it.kind == film.kind && it.itemId == film.id && it.episode == "" }), external = film.name) }

    fun play(url: String, item: VodItem? = null, episode: String = "", startMs: Long = 0, external: String? = null) {
        viewModelScope.launch {
            val p = item?.let { providerOf(it) } ?: provider.value
            // Parental controls: a locked category's titles need the PIN. shortcut: no VOD age ratings (list APIs carry none), add them if a provider field proves reliable.
            if (item != null && !unlocked(item)) return@launch
            val real = if (url.startsWith(org.imdtv.iptvtv.data.source.STREMIO_PLAY) && p != null) {
                runCatching { (source(p) as? org.imdtv.iptvtv.data.source.StremioSource)?.stream(url) }.getOrNull()
                    ?: return@launch run { android.widget.Toast.makeText(app, R.string.vod_stremio_no_stream, android.widget.Toast.LENGTH_LONG).show() }
            } else url
            if (external != null) {
                val link = if (org.imdtv.iptvtv.data.source.isStalkerLink(real)) runCatching { c.stalkerLinks.resolve(real) }.getOrNull() else real
                val opened = link != null && org.imdtv.iptvtv.player.canOpenExternally(link) &&
                    org.imdtv.iptvtv.player.openExternally(app, org.imdtv.iptvtv.data.source.streamRequest(link, p?.userAgent, p?.login()), external, startMs)
                if (!opened) android.widget.Toast.makeText(app, R.string.vod_external_none, android.widget.Toast.LENGTH_LONG).show()
                return@launch
            }
            // #47: Plex keeps sidecar subtitles as separate streams; a failed lookup just plays without them.
            val subs = if (p?.type == org.imdtv.iptvtv.data.db.ProviderType.PLEX && item != null)
                runCatching { source(p).subtitles(episode.ifEmpty { item.remoteId }) }.getOrDefault(emptyList()) else emptyList()
            startPlay(p, real, item, episode, startMs, subs + onlineSubs(item, episode))
        }
    }

    /** #133: a subtitle file from the user's OpenSubtitles/SubDL account; none when it's off or nothing matches. */
    private suspend fun onlineSubs(item: VodItem?, episode: String): List<org.imdtv.iptvtv.data.source.SideSubtitle> {
        item ?: return emptyList()
        val s = c.settings.settings.first()
        val src = runCatching { org.imdtv.iptvtv.data.source.OnlineSubs.valueOf(s.onlineSubs) }.getOrDefault(org.imdtv.iptvtv.data.source.OnlineSubs.OFF)
        if (src == org.imdtv.iptvtv.data.source.OnlineSubs.OFF) return emptyList()
        val ep = details.value[item.detailKey]?.episodes?.firstOrNull { it.remoteId == episode }
        return c.onlineSubtitles.find(src, s.onlineSubsKey, org.imdtv.iptvtv.data.source.subtitleQuery(item.name), item.year,
            ep?.season, ep?.number, s.subtitleLanguage ?: java.util.Locale.getDefault().language)
    }

    /** #41: (label, direct link) for each source the Stremio add-ons have for [url]; empty for other playlists or none. */
    suspend fun sourceChoices(url: String, item: VodItem): List<Pair<String, String>> {
        if (!url.startsWith(org.imdtv.iptvtv.data.source.STREMIO_PLAY)) return emptyList()
        val p = providerOf(item) ?: provider.value ?: return emptyList()
        return runCatching { (source(p) as? org.imdtv.iptvtv.data.source.StremioSource)?.streams(url) }.getOrNull().orEmpty()
    }

    val parentalOn: StateFlow<Boolean> = c.settings.settings.map { it.parentalOn }.stateIn(viewModelScope, SharingStarted.Eagerly, false)
    /** Empty = the provider's name again. */
    fun renameCategory(cat: CategoryEntity, name: String) { viewModelScope.launch { c.db.categoryDao().setCustomName(cat.id, name.trim().ifEmpty { null }) } }

    /** Hold OK on a category in the rail › Enable / Disable Parental Lock; unlocking takes the PIN. */
    fun setParentalLock(cat: CategoryEntity, on: Boolean) {
        viewModelScope.launch { if (on || c.parental.askPin()) c.db.categoryDao().setParentalLock(cat.id, on) }
    }

    private fun startPlay(p: ProviderEntity?, url: String, item: VodItem?, episode: String, startMs: Long,
                          subs: List<org.imdtv.iptvtv.data.source.SideSubtitle> = emptyList()) {
        player.play(url, p?.userAgent, p?.login(), vod = true, startMs = startMs, subtitles = subs,
            parallel = p?.type == org.imdtv.iptvtv.data.db.ProviderType.PLEX || p?.type == org.imdtv.iptvtv.data.db.ProviderType.JELLYFIN || p?.type == org.imdtv.iptvtv.data.db.ProviderType.EMBY)
        learn?.cancel()
        introJob?.cancel()
        intro.value = null
        if (p?.type?.mediaServer == true && item?.kind == Kind.SERIES && episode.isNotEmpty()) introJob = viewModelScope.launch {
            runCatching { source(p).intro(episode) }.onFailure { Log.i("IptvVod", "No intro markers: $it") }.getOrNull()?.let { intro.value = url to listOf(org.imdtv.iptvtv.data.addons.SkipPart(it.first, it.last)) }
        } else if (item?.kind == Kind.SERIES && episode.isNotEmpty()) introJob = viewModelScope.launch {
            val s = c.settings.settings.first()
            val ep = details.value[item.detailKey]?.episodes?.firstOrNull { it.remoteId == episode }
            if (!s.introDb || !s.tmdbOn || ep == null) return@launch
            val imdb = c.tmdb.imdbId(s.tmdbKey, item.name, item.year) ?: return@launch
            runCatching { c.introDb.parts(imdb, ep.season, ep.number) }.onFailure { Log.i("IptvVod", "IntroDB: ${it.javaClass.simpleName}") }.getOrNull()?.takeIf { it.isNotEmpty() }?.let { intro.value = url to it }
        }
        stayedOn = null
        playing = item?.takeIf { it.kind == Kind.SERIES }?.let { Triple(url, it, episode) }
        if (item == null) return
        p?.let { c.watchProgress.start(it.id, item.kind, item.id, episode, url) }
        val key = heightKey(item)
        learn = viewModelScope.launch {
            // Only while this stream is still the one playing: a live channel tuned after a failed start mustn't count.
            val h = player.formats.takeWhile { player.playingUrl.value == url }.firstOrNull { f -> f.height != null }?.height ?: return@launch
            if (learnedHeights.value[key] != h) { heightPrefs.edit().putInt(key, h).apply(); learnedHeights.value = learnedHeights.value + (key to h) }
        }
    }

    companion object {
        const val ROW_LIMIT = 30
        const val GRID_LIMIT = 600
        /** shortcut: a grid holds its whole category in memory; page it from the database if libraries pass this. */
        const val GRID_MAX = 20_000
        /** The Continue watching pseudo-category (not a row in the category table). */
        const val CONTINUE_ID = -2L
        /** #201 Recently added pseudo-category. */
        const val RECENT_ID = -3L
        /** Trending (TMDB) pseudo-category. */
        const val TRENDING_ID = -4L
        /** #273: Unwatched Favourites pseudo-category. */
        const val UNWATCHED_ID = -5L
        /** Trakt watchlist pseudo-category. */
        const val WATCHLIST_ID = -6L
        /** Favourites pseudo-category. */
        const val FAVOURITES_ID = -7L
        /** Automatic library: genre g is the pseudo-category GENRE_BASE - g. */
        const val GENRE_BASE = -100L
    }
}

/** #273: whether a favourite is still to watch: a film not finished, a series with nothing finished or, once its [episodes] are known, one of them not finished. */
internal fun unwatched(kind: Kind, finished: Set<String>, episodes: List<String>?): Boolean =
    finished.isEmpty() || kind == Kind.SERIES && episodes != null && episodes.any { it !in finished }
