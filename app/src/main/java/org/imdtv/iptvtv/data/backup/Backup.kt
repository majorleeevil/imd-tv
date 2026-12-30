package org.imdtv.iptvtv.data.backup

import org.imdtv.iptvtv.R
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.imdtv.iptvtv.data.settings.AppSettings
import org.imdtv.iptvtv.data.settings.DateFormat
import org.imdtv.iptvtv.data.settings.AudioDecoder
import org.imdtv.iptvtv.data.settings.GuideKind
import org.imdtv.iptvtv.data.settings.HeaderSize
import org.imdtv.iptvtv.data.settings.LogoKind
import org.imdtv.iptvtv.data.settings.PlayerClock
import org.imdtv.iptvtv.data.settings.ThemeColour
import org.imdtv.iptvtv.data.settings.themeIdOf
import org.imdtv.iptvtv.data.settings.withUserGuides

const val BACKUP_VERSION = 1

class BackupException(message: String, @androidx.annotation.StringRes val resId: Int? = null) : Exception(message) {
    /** The message in the app's language where it has a resource, else the English text. */
    fun localized(context: android.content.Context): String = resId?.let { context.getString(it) } ?: message.orEmpty()
}

/** Backup file (spec §7). Holds no username or password unless Include Playlist Login Details was ticked; enums are stored by name so unknown ones read as defaults. */
@Serializable
data class Backup(val version: Int = BACKUP_VERSION, val playlists: List<BPlaylist>, @Serializable(with = NamedSettings::class) val settings: BSettings,
    /** Channels merged across playlists (older backups have none). */
    val crossMerges: List<BCrossMerge> = emptyList(),
    /** #289: places in [playlists] in the user's order; empty = never changed, or an older backup. */
    val playlistOrder: List<Int> = emptyList())

/** [member] of playlist number [from] plays through [head] of playlist number [to] (places in [Backup.playlists], remote ids). */
@Serializable
data class BCrossMerge(val from: Int, val member: String, val to: Int, val head: String)

@Serializable
data class BPlaylist(
    val name: String,
    val type: String,
    val url: String,
    val userAgent: String?,
    val streamFormat: String,
    val nameStrip: String,
    val epgSources: List<BEpgSource>,
    val categories: List<BCategory>,
    val groups: List<BGroup>,
    val favourites: List<BFavourite>,
    val categoryStrip: String = "",
    /** Where movies and episodes were left (older backups have none). */
    val progress: List<BProgress> = emptyList(),
    /** The user's channel order within live categories (older backups have none). */
    val channelOrder: List<BChannelOrder> = emptyList(),
    /** Kinds the playlist doesn't load (older backups: all loaded). */
    val contentOff: String = "",
    /** "Use this playlist" (older backups: on). */
    val enabled: Boolean = true,
    /** Channel numbers the user changed (older backups have none). */
    val channelNumbers: List<BChannelNumber> = emptyList(),
    /** Channels with Parental Lock on, by remote id (older backups have none). */
    val lockedChannels: List<String> = emptyList(),
    /** Channels moved to another of the playlist's categories (#211; older backups have none). */
    val movedChannels: List<BMove> = emptyList(),
    /** Channels hidden one by one, by remote id (older backups have none; a sync follower kept showing them, #22). */
    val hiddenChannels: List<String> = emptyList(),
    /** Renamed channels and channels with their own guide offset (older backups have none). */
    val channelEdits: List<BChannelEdit> = emptyList(),
    /** Channels merged by hand (older backups have none). */
    val merges: List<BMerge> = emptyList(),
    /** Merge channels for this playlist (older backups: on). */
    val mergeOn: Boolean = true,
    /** #149: catch-up offset in minutes (older backups: 0). */
    val catchUpOffsetMinutes: Int = 0,
    /** Guides picked or removed by hand per channel (older backups have none). */
    val guideLinks: List<BGuideLink> = emptyList(),
    /** The login, only when Include Playlist Login Details was ticked (M3U: the one taken out of its address; older backups have none). */
    @OptIn(kotlinx.serialization.ExperimentalSerializationApi::class) @kotlinx.serialization.EncodeDefault(kotlinx.serialization.EncodeDefault.Mode.NEVER)
    val username: String? = null, // left out of the file when not saved
    @OptIn(kotlinx.serialization.ExperimentalSerializationApi::class) @kotlinx.serialization.EncodeDefault(kotlinx.serialization.EncodeDefault.Mode.NEVER)
    val password: String? = null,
)

@Serializable
data class BChannelEdit(val channel: String, val name: String? = null, val offsetMinutes: Int? = null,
                        /** A logo picked by its web address (a file on this box can't travel; older backups have none, #62). */
                        val logo: String? = null)

/**
 * "Use guide from…" / "Remove guide" on a channel (#62): [source] = the guide's address, or "own:N" for the playlist's
 * own guide N (its address carries the login); [xmltvId] "" = no guide.
 */
@Serializable
data class BGuideLink(val channel: String, val source: String, val xmltvId: String)

/** [member] plays through [head]; both remote ids. */
@Serializable
data class BMerge(val member: String, val head: String)

@Serializable
data class BMove(val channel: String, val category: String)

@Serializable
data class BChannelNumber(val channel: String, val number: Int)

/** [url] null = the playlist's own guide, whose URL carries the login: restored from the new login. */
@Serializable
data class BEpgSource(val url: String?, val name: String?, val priority: Int, val offsetMinutes: Int)

@Serializable
data class BCategory(val kind: String, val remoteId: String, val hidden: Boolean, val sortOrder: Int, val pinned: Boolean, val sortBy: String? = null, val parentalLock: Boolean = false, val customName: String? = null)

/** [channels] are channel remoteIds in group order. */
@Serializable
data class BGroup(val name: String, val sortOrder: Int, val channels: List<String>, val placement: String = "NORMAL", val sortBy: String? = null)

@Serializable
data class BFavourite(val kind: String, val remoteId: String)

/** [category] is a LIVE category remoteId; [channels] are the placed channels' remoteIds in order. */
@Serializable
data class BChannelOrder(val category: String, val channels: List<String>)

/** [remoteId] of the movie or series; [episode] the episode's remoteId ("" for a movie). */
@Serializable
data class BProgress(val kind: String, val remoteId: String, val episode: String, val positionMs: Long, val durationMs: Long,
                     val updatedAt: Long, val completed: Boolean)

/** One for every default below: an AppSettings() in each made [BSettings] so big that R8 never finished the release build. */
private val DEFAULTS = AppSettings()

/** [AppSettings] minus lastLiveChannelId (a row id, meaningless after restore). */
@Serializable
data class BSettings(
    val theme: String = DEFAULTS.theme.name,
    val themeColour: String = DEFAULTS.themeColour.name,
    val autoplayOnScroll: Boolean = DEFAULTS.autoplayOnScroll,
    val audioDecoder: String = DEFAULTS.audioDecoder.name,
    val lastChannelOnStart: Boolean = DEFAULTS.lastChannelOnStart,
    val confirmExit: Boolean = DEFAULTS.confirmExit,
    val startOnBoot: Boolean = DEFAULTS.startOnBoot,
    val epgUpdateIntervalHours: Int = DEFAULTS.epgUpdateIntervalHours,
    val epgUpdateOnStart: Boolean = DEFAULTS.epgUpdateOnStart,
    val epgUpdateOnPlaylistChange: Boolean = DEFAULTS.epgUpdateOnPlaylistChange,
    val epgDaysToKeep: Int = DEFAULTS.epgDaysToKeep,
    val epgPastDays: Int = DEFAULTS.epgPastDays,
    val matchTvLanguage: Boolean = DEFAULTS.matchTvLanguage,
    val logoOrder: List<String> = DEFAULTS.logoOrder.map { it.name },
    val guideOrder: List<String> = DEFAULTS.guideOrder.map { it.name },
    val borrowSiblingGuide: Boolean = DEFAULTS.borrowSiblingGuide,
    val hideHeaderChannels: Boolean = DEFAULTS.hideHeaderChannels,
    val showDateTime: Boolean = DEFAULTS.showDateTime,
    val showPing: Boolean = DEFAULTS.showPing,
    val subtitlesOn: Boolean = DEFAULTS.subtitlesOn,
    val subtitleLanguage: String? = DEFAULTS.subtitleLanguage,
    val recordingOn: Boolean = DEFAULTS.recordingOn,
    val recordButtons: Boolean = DEFAULTS.recordButtons,
    val recordTo: String = DEFAULTS.recordTo.name,
    val shiftTo: String = DEFAULTS.shiftTo.name,
    val startEarlyMin: Int = DEFAULTS.startEarlyMin,
    val endLateMin: Int = DEFAULTS.endLateMin,
    val keepAwake: Boolean = DEFAULTS.keepAwake,
    val smbServer: String = "",
    val smbShare: String = "",
    val smbFolder: String = "",
    val smbUser: String = "",
    val playlistUpdateHours: Int = DEFAULTS.playlistUpdateHours,
    val serverUpdateHours: Int? = null, // null: a backup from before 1.2, when both shared playlistUpdateHours
    val serverUpdateOnStart: Boolean = DEFAULTS.serverUpdateOnStart,
    val remoteButtons: String = DEFAULTS.remoteButtons,
    val numberButtonsForChannels: Boolean = DEFAULTS.numberButtonsForChannels,
    val sportsTab: Boolean = DEFAULTS.sportsTab,
    val vodTabs: Boolean = DEFAULTS.vodTabs,
    val vodAllOneList: Boolean = DEFAULTS.vodAllOneList,
    val vodTidyTitles: Boolean = DEFAULTS.vodTidyTitles,
    val vodRecentlyAdded: Boolean = DEFAULTS.vodRecentlyAdded,
    val vodTrending: Boolean = DEFAULTS.vodTrending,
    val vodAutoLibrary: Boolean = DEFAULTS.vodAutoLibrary,
    val vodAutoLibraryAll: Boolean = DEFAULTS.vodAutoLibraryAll,
    val spoilerFree: Boolean = DEFAULTS.spoilerFree,
    val okFullScreen: Boolean = DEFAULTS.okFullScreen,
    val sportsReminders: Boolean = DEFAULTS.sportsReminders,
    val matchFrameRate: Boolean = DEFAULTS.matchFrameRate,
    val skipForwardS: Int = DEFAULTS.skipForwardS,
    val skipBackS: Int = DEFAULTS.skipBackS,
    val mediaKeysSkip: Boolean = DEFAULTS.mediaKeysSkip,
    val homeLive: Boolean = DEFAULTS.homeLive,
    val homeVod: Boolean = DEFAULTS.homeVod,
    val nameGuideAuto: Boolean = DEFAULTS.nameGuideAuto,
    val sports: List<String> = DEFAULTS.sports.toList(),
    val sportsSport: String = DEFAULTS.sportsSport,
    val sportsLeagues: List<String> = emptyList(),
    val homeSportCats: List<String> = emptyList(),
    val sportsTeams: List<String> = emptyList(),
    val sportsPreviewFade: Boolean = DEFAULTS.sportsPreviewFade,
    val sportsTeamResults: Boolean = DEFAULTS.sportsTeamResults,
    val sportsFocusPreview: Boolean = DEFAULTS.sportsFocusPreview,
    val guideRows: Int = DEFAULTS.guideRows,
    val multiLineGuide: Boolean = DEFAULTS.multiLineGuide,
    val zapLeftRight: Boolean = DEFAULTS.zapLeftRight,
    val dpadKeys: String = DEFAULTS.dpadKeys,
    val backToFullScreen: Boolean = DEFAULTS.backToFullScreen,
    val backToCategories: Boolean = DEFAULTS.backToCategories,
    val showChannelNumbers: Boolean = DEFAULTS.showChannelNumbers,
    val clock24h: Boolean = DEFAULTS.clock24h,
    /** Before Live TV only / Universal (true = Universal); read only when [playerClockMode] is absent. */
    val playerClock: Boolean = false,
    val playerClockMode: String? = null,
    val showDate: Boolean = DEFAULTS.showDate,
    val themeLooks: Map<String, String> = emptyMap(),
    val guidesOff: List<String> = emptyList(),
    val topMenuOrder: List<String> = emptyList(),
    val topMenuNames: Map<String, String> = emptyMap(),
    val topMenuHidden: List<String> = emptyList(),
    val topMenuStyle: String? = null,
    val topMenuDim: String? = null,
    val topMenuOpenOnHighlight: Boolean = DEFAULTS.topMenuOpenOnHighlight,
    val homeHidden: List<String> = emptyList(),
    val homeOn: Boolean = true,
    val homeOrder: List<String> = emptyList(),
    val logoCountries: List<String>? = null,
    val liveSubtitlesOn: Boolean = DEFAULTS.liveSubtitlesOn,
    val videoAspect: String? = null,
    val vodTwoRows: Boolean = DEFAULTS.vodTwoRows,
    val titleSize: String? = null,
    val logoSize: String? = null,
    val vodTitleSize: String? = null,
    val epgTextSize: String? = null,
    val guideLogos: Boolean = false, // old backups only
    val guideDisplay: String? = null,
    val vodSort: String? = null,
    /** Parental controls: the PIN and backup word as hashes only; sync passes them on to followers. */
    val parentalOn: Boolean = false,
    val parentalPin: String? = null,
    val parentalWord: String? = null,
    val ageLimit: String? = null,
    val unlockFor: String? = null,
    val lockUnrated: Boolean = false,
    val lockSettings: Boolean = false,
    val catchUpOn: Boolean = DEFAULTS.catchUpOn,
    val holdBackOther: Boolean = DEFAULTS.holdBackOther,
    val holdBackToPlaying: Boolean = DEFAULTS.holdBackToPlaying,
    /** Up to 1.3.1, and for a follower that still has it; read only when [guideTimeoutSec] is absent. */
    val guideTimeoutMin: Int = 0,
    val guideTimeoutSec: Int? = null,
    val descScrollSec: Int = DEFAULTS.descScrollSec,
    val infoBarSec: Int = DEFAULTS.infoBarSec,
    val favouritesSortBy: String? = null,
    val showRecent: Boolean = DEFAULTS.showRecent,
    val showLiveBadge: Boolean = DEFAULTS.showLiveBadge,
    val showCatchUpCategory: Boolean = DEFAULTS.showCatchUpCategory,
    val showNavHints: Boolean = DEFAULTS.showNavHints,
    val showCategoryCounts: Boolean = DEFAULTS.showCategoryCounts,
    val showOverlayRecents: Boolean = DEFAULTS.showOverlayRecents,
    val railHoldJump: Boolean = DEFAULTS.railHoldJump,
    val railHoldSides: Boolean = DEFAULTS.railHoldSides,
    val genreGroups: Boolean = DEFAULTS.genreGroups,
    val autoGuide: Boolean = DEFAULTS.autoGuide, val autoGuideCountry: String = DEFAULTS.autoGuideCountry,
    val onlineSubs: String = DEFAULTS.onlineSubs,
    val globalGroups: Boolean = DEFAULTS.globalGroups,
    val groupsAbovePlaylists: Boolean = DEFAULTS.groupsAbovePlaylists,
    val subtitleBackground: Boolean = DEFAULTS.subtitleBackground,
    /** #289. Null in older backups: this box's own stay. A sync follower always keeps its own. */
    val timeshiftMinutes: Int? = null,
    val bufferSeconds: Int? = null,
    val audioDelayMs: Int? = null,
    val favouritesPerPlaylist: Boolean = DEFAULTS.favouritesPerPlaylist,
    val customColours: String = DEFAULTS.customColours,
    val railOtherPlaylists: Boolean = DEFAULTS.railOtherPlaylists,
    val autoHideMenu: Boolean = DEFAULTS.autoHideMenu,
    val railOpenOnFocus: Boolean = DEFAULTS.railOpenOnFocus,
    val dateMonthFirst: Boolean = false, // older versions read this; Date format is in [dateFormat]
    val dateFormat: String? = null,
    val clock12Colon: Boolean = DEFAULTS.clock12Colon,
    val categoriesAz: Boolean = DEFAULTS.categoriesAz,
    val wideGuideNames: Boolean = false, // before #223; still written for older versions
    val channelWidth: String? = null,
    val markPlaying: Boolean = DEFAULTS.markPlaying,
    val playlistInPlayer: Boolean = DEFAULTS.playlistInPlayer,
    val playlistInGuide: Boolean = DEFAULTS.playlistInGuide,
    val railDocked: Boolean = DEFAULTS.railDocked,
    /** Up to 1.3: tiles or picture in picture; still written for those versions. */ val multiPip: Boolean = false,
    val multiLayout: String? = null,
    val multiFrame: Boolean = DEFAULTS.multiFrame,
    val multiAddTile: Boolean = DEFAULTS.multiAddTile,
    val playlistUpdateOnStart: Boolean = DEFAULTS.playlistUpdateOnStart,
    val vodAudioLanguage: String? = DEFAULTS.vodAudioLanguage,
    val autoplayNext: Boolean = DEFAULTS.autoplayNext,
    val externalPlayer: Boolean = DEFAULTS.externalPlayer,
    val headerSize: String = DEFAULTS.headerSize.name,
    val previewFade: Boolean = DEFAULTS.previewFade,
    val themeDark: Boolean = DEFAULTS.themeDark,
    /** The guide order with "Your EPG sources"; absent in older backups, whose [guideOrder] then gets it added. */
    val guideKinds: List<String>? = null,
    // Absent in older backups. Merging changes which channels a list shows, so a follower without them didn't match (#22).
    val removeNameSymbols: Boolean = DEFAULTS.removeNameSymbols,
    val capitaliseNames: Boolean = DEFAULTS.capitaliseNames,
    val mergeChannels: Boolean = DEFAULTS.mergeChannels,
    val mergeAcross: Boolean = DEFAULTS.mergeAcross,
    val mergeBy: String = DEFAULTS.mergeBy.name,
    val updateSpeed: String = DEFAULTS.updateSpeed.name,
    val leftHoldCatchUp: Boolean = DEFAULTS.leftHoldCatchUp,
    val wrapChannelList: Boolean = DEFAULTS.wrapChannelList,
    val reminderSwitch: Boolean = DEFAULTS.reminderSwitch,
    val voiceSearch: Boolean = DEFAULTS.voiceSearch,
    val logoEven: Boolean = DEFAULTS.logoEven,
    val logoLeft: Boolean = DEFAULTS.logoLeft,
    val openGuidesAll: Boolean = DEFAULTS.openGuidesAll,
    val vodUnwatchedFavs: Boolean = DEFAULTS.vodUnwatchedFavs,
    val tmdbDetails: Boolean = DEFAULTS.tmdbDetails,
    val backupNas: Boolean = DEFAULTS.backupNas,
    val backupTo: String = DEFAULTS.backupTo.name,
    val upToPreview: Boolean = DEFAULTS.upToPreview,
    val backLastChannel: Boolean = DEFAULTS.backLastChannel,
    val arrowsSkip: Boolean = DEFAULTS.arrowsSkip,
    val playerTags: Boolean = DEFAULTS.playerTags,
    val playerDescription: Boolean = DEFAULTS.playerDescription,
    val whatsNewOn: Boolean = DEFAULTS.whatsNewOn,
    val channelTiles: Boolean = DEFAULTS.channelTiles,
    val simpleMode: Boolean = DEFAULTS.simpleMode,
    val introDb: Boolean = DEFAULTS.introDb,
    val playlistColours: Boolean = DEFAULTS.playlistColours,
    val homeChannels: String = DEFAULTS.homeChannels,
    val appFont: String = DEFAULTS.appFont,
    val askFromStart: Boolean = DEFAULTS.askFromStart,
    val doubleBackExit: Boolean = DEFAULTS.doubleBackExit,
    val updateCheck: Boolean = DEFAULTS.updateCheck,
    val numberPerCategory: Boolean = DEFAULTS.numberPerCategory,
    val continueFirst: Boolean = DEFAULTS.continueFirst,
    val continueWide: Boolean = DEFAULTS.continueWide,
    val continueEpisode: Boolean = DEFAULTS.continueEpisode,
    val multiNames: Boolean = DEFAULTS.multiNames,
    val tmdbTag: Boolean = DEFAULTS.tmdbTag,
    val oneDownload: Boolean = DEFAULTS.oneDownload,
    val allChannels: Boolean = DEFAULTS.allChannels,
    val sportsFollowedOnly: Boolean = DEFAULTS.sportsFollowedOnly,
    val startOnFavourite: Boolean = DEFAULTS.startOnFavourite,
    /** The settings the file or the sync master named ([NamedSettings]); null = made here, so all of them. Never written. */
    @OptIn(kotlinx.serialization.ExperimentalSerializationApi::class) @kotlinx.serialization.EncodeDefault(kotlinx.serialization.EncodeDefault.Mode.NEVER)
    val named: List<String>? = null,
) {
    /** These settings, with [now]'s for the ones an older version didn't know. */
    fun over(now: AppSettings): BSettings {
        if (named == null) return this
        val mine = backupJson.encodeToJsonElement(serializer(), of(now)).jsonObject
        val theirs = backupJson.encodeToJsonElement(serializer(), this).jsonObject.filterKeys { it in named }
        // Named only under its old name: ours under the new one would win.
        val renamed = RENAMED.filter { (old, new) -> old in named && new !in named }.map { it.second }
        return backupJson.decodeFromJsonElement(serializer(), kotlinx.serialization.json.JsonObject(mine - renamed.toSet() + theirs))
    }

    fun toAppSettings(lastLiveChannelId: Long?): AppSettings {
        val d = AppSettings()
        return AppSettings(
            theme = themeIdOf(theme),
            themeColour = ThemeColour.entries.find { it.name == themeColour } ?: d.themeColour,
            autoplayOnScroll = autoplayOnScroll,
            audioDecoder = AudioDecoder.entries.find { it.name == audioDecoder } ?: d.audioDecoder,
            lastChannelOnStart = lastChannelOnStart,
            confirmExit = confirmExit,
            zapLeftRight = zapLeftRight, dpadKeys = dpadKeys, backToFullScreen = backToFullScreen, backToCategories = backToCategories, showChannelNumbers = showChannelNumbers, clock24h = clock24h,
            playerClock = PlayerClock.entries.find { it.name == playerClockMode } ?: if (playerClock) PlayerClock.ALL else PlayerClock.OFF,
            showDate = showDate, themeLooks = themeLooks, guidesOff = guidesOff.toSet(), topMenuOrder = topMenuOrder, topMenuNames = topMenuNames, topMenuHidden = topMenuHidden.toSet(),
            topMenuStyle = org.imdtv.iptvtv.data.settings.TopMenuStyle.entries.find { it.name == topMenuStyle } ?: d.topMenuStyle,
            topMenuDim = org.imdtv.iptvtv.data.settings.TopMenuDim.entries.find { it.name == topMenuDim } ?: d.topMenuDim, topMenuOpenOnHighlight = topMenuOpenOnHighlight, homeHidden = homeHidden.toSet(), homeOn = homeOn, homeOrder = homeOrder, logoCountries = logoCountries?.toSet(), liveSubtitlesOn = liveSubtitlesOn, showRecent = showRecent, showOverlayRecents = showOverlayRecents, showLiveBadge = showLiveBadge, showCatchUpCategory = showCatchUpCategory, showNavHints = showNavHints, showCategoryCounts = showCategoryCounts, railHoldJump = railHoldJump, railHoldSides = railHoldSides, genreGroups = genreGroups, autoGuide = autoGuide, autoGuideCountry = autoGuideCountry, onlineSubs = onlineSubs, globalGroups = globalGroups, groupsAbovePlaylists = groupsAbovePlaylists, subtitleBackground = subtitleBackground, favouritesPerPlaylist = favouritesPerPlaylist, customColours = customColours, railOtherPlaylists = railOtherPlaylists, autoHideMenu = autoHideMenu, railOpenOnFocus = railOpenOnFocus, dateFormat = dateFormat?.let { n -> DateFormat.entries.find { it.name == n } } ?: if (dateMonthFirst) DateFormat.MD else DateFormat.DM, clock12Colon = clock12Colon, categoriesAz = categoriesAz, channelWidth = org.imdtv.iptvtv.data.settings.ChannelWidth.entries.find { it.name == channelWidth } ?: if (wideGuideNames) org.imdtv.iptvtv.data.settings.ChannelWidth.XLARGE else d.channelWidth, markPlaying = markPlaying, playlistInPlayer = playlistInPlayer, playlistInGuide = playlistInGuide, railDocked = railDocked, multiLayout = org.imdtv.iptvtv.data.settings.MultiLayout.entries.find { it.name == multiLayout } ?: if (multiPip) org.imdtv.iptvtv.data.settings.MultiLayout.PIP else d.multiLayout, multiFrame = multiFrame, autoplayNext = autoplayNext, externalPlayer = externalPlayer,
            videoAspect = org.imdtv.iptvtv.data.settings.VideoAspect.entries.find { it.name == videoAspect } ?: org.imdtv.iptvtv.data.settings.VideoAspect.AUTO,
            vodTwoRows = vodTwoRows,
            logoSize = org.imdtv.iptvtv.data.settings.LogoSize.entries.find { it.name == logoSize } ?: org.imdtv.iptvtv.data.settings.LogoSize.MEDIUM,
            titleSize = org.imdtv.iptvtv.data.settings.TitleSize.entries.find { it.name == titleSize } ?: org.imdtv.iptvtv.data.settings.TitleSize.LARGE,
            vodTitleSize = org.imdtv.iptvtv.data.settings.TitleSize.entries.find { it.name == vodTitleSize } ?: org.imdtv.iptvtv.data.settings.TitleSize.LARGE,
            epgTextSize = org.imdtv.iptvtv.data.settings.EpgTextSize.entries.find { it.name == epgTextSize } ?: org.imdtv.iptvtv.data.settings.EpgTextSize.MEDIUM,
            guideDisplay = org.imdtv.iptvtv.data.settings.GuideChannelDisplay.entries.find { it.name == guideDisplay } ?: if (guideLogos) org.imdtv.iptvtv.data.settings.GuideChannelDisplay.LOGO else org.imdtv.iptvtv.data.settings.GuideChannelDisplay.NAME,
            vodSort = org.imdtv.iptvtv.data.settings.VodSort.entries.find { it.name == vodSort } ?: org.imdtv.iptvtv.data.settings.VodSort.PLAYLIST,
            parentalOn = parentalOn && parentalPin != null, parentalPin = parentalPin, parentalWord = parentalWord,
            ageLimit = org.imdtv.iptvtv.data.parental.AgeLimit.entries.find { it.name == ageLimit } ?: org.imdtv.iptvtv.data.parental.AgeLimit.A12,
            unlockFor = org.imdtv.iptvtv.data.parental.UnlockFor.entries.find { it.name == unlockFor } ?: org.imdtv.iptvtv.data.parental.UnlockFor.APP,
            lockUnrated = lockUnrated, lockSettings = lockSettings,
            catchUpOn = catchUpOn, holdBackOther = holdBackOther, holdBackToPlaying = holdBackToPlaying, guideTimeoutSec = guideTimeoutSec ?: (guideTimeoutMin * 60), descScrollSec = descScrollSec, infoBarSec = infoBarSec, favouritesSortBy = favouritesSortBy?.let { n -> org.imdtv.iptvtv.data.db.SortBy.entries.find { it.name == n } },
            headerSize = HeaderSize.entries.find { it.name == headerSize } ?: d.headerSize, previewFade = previewFade, themeDark = themeDark,
            removeNameSymbols = removeNameSymbols, capitaliseNames = capitaliseNames, mergeChannels = mergeChannels, mergeAcross = mergeAcross,
            mergeBy = org.imdtv.iptvtv.data.settings.MergeBy.entries.find { it.name == mergeBy } ?: d.mergeBy,
            startOnBoot = startOnBoot,
            epgUpdateIntervalHours = epgUpdateIntervalHours,
            epgUpdateOnStart = epgUpdateOnStart,
            updateSpeed = org.imdtv.iptvtv.data.settings.UpdateSpeed.entries.find { it.name == updateSpeed } ?: d.updateSpeed,
            leftHoldCatchUp = leftHoldCatchUp, wrapChannelList = wrapChannelList, reminderSwitch = reminderSwitch,
            voiceSearch = voiceSearch,
            logoEven = logoEven, logoLeft = logoLeft, openGuidesAll = openGuidesAll, vodUnwatchedFavs = vodUnwatchedFavs, tmdbDetails = tmdbDetails,
            backupNas = backupNas,
            backupTo = org.imdtv.iptvtv.data.settings.BackupTo.entries.find { it.name == backupTo } ?: d.backupTo,
            upToPreview = upToPreview, backLastChannel = backLastChannel,
            continueEpisode = continueEpisode, multiNames = multiNames, tmdbTag = tmdbTag, oneDownload = oneDownload,
            arrowsSkip = arrowsSkip, playerTags = playerTags, playerDescription = playerDescription, whatsNewOn = whatsNewOn, channelTiles = channelTiles, simpleMode = simpleMode, introDb = introDb, playlistColours = playlistColours, homeChannels = homeChannels, appFont = appFont, askFromStart = askFromStart, doubleBackExit = doubleBackExit, updateCheck = updateCheck, numberPerCategory = numberPerCategory, continueFirst = continueFirst, continueWide = continueWide, allChannels = allChannels, sportsFollowedOnly = sportsFollowedOnly, startOnFavourite = startOnFavourite,
            epgUpdateOnPlaylistChange = epgUpdateOnPlaylistChange,
            epgDaysToKeep = epgDaysToKeep,
            epgPastDays = epgPastDays,
            lastLiveChannelId = lastLiveChannelId,
            matchTvLanguage = matchTvLanguage,
            logoOrder = logoOrder.mapNotNull { n -> LogoKind.entries.find { it.name == n } }.distinct().ifEmpty { d.logoOrder },
            guideOrder = guideKinds?.let(::guideKindsOf)?.ifEmpty { null }
                ?: guideKindsOf(guideOrder).ifEmpty { null }?.let(::withUserGuides) ?: d.guideOrder,
            borrowSiblingGuide = borrowSiblingGuide,
            hideHeaderChannels = hideHeaderChannels,
            showDateTime = showDateTime,
            showPing = showPing,
            guideRows = guideRows,
            multiLineGuide = multiLineGuide,
            subtitlesOn = subtitlesOn,
            subtitleLanguage = subtitleLanguage,
            recordingOn = recordingOn, recordButtons = recordButtons,
            recordTo = org.imdtv.iptvtv.recording.RecStorage.entries.find { it.name == recordTo } ?: d.recordTo,
            shiftTo = org.imdtv.iptvtv.recording.RecStorage.entries.find { it.name == shiftTo } ?: d.shiftTo,
            startEarlyMin = startEarlyMin,
            endLateMin = endLateMin,
            keepAwake = keepAwake,
            smbServer = smbServer, smbShare = smbShare, smbFolder = smbFolder, smbUser = smbUser,
            playlistUpdateHours = playlistUpdateHours, serverUpdateHours = serverUpdateHours ?: playlistUpdateHours, serverUpdateOnStart = serverUpdateOnStart, multiAddTile = multiAddTile, playlistUpdateOnStart = playlistUpdateOnStart, vodAudioLanguage = vodAudioLanguage, remoteButtons = remoteButtons, numberButtonsForChannels = numberButtonsForChannels,
            sportsTab = sportsTab, vodTabs = vodTabs, vodAllOneList = vodAllOneList, vodTidyTitles = vodTidyTitles, vodRecentlyAdded = vodRecentlyAdded, vodTrending = vodTrending, vodAutoLibrary = vodAutoLibrary, vodAutoLibraryAll = vodAutoLibraryAll, spoilerFree = spoilerFree, okFullScreen = okFullScreen, sportsReminders = sportsReminders, matchFrameRate = matchFrameRate, skipForwardS = skipForwardS, skipBackS = skipBackS, mediaKeysSkip = mediaKeysSkip, homeLive = homeLive, homeVod = homeVod, nameGuideAuto = nameGuideAuto, sports = sports.toSet(), sportsSport = sportsSport, sportsLeagues = sportsLeagues.toSet(), homeSportCats = homeSportCats.toSet(),
            sportsTeams = sportsTeams.toSet(), sportsPreviewFade = sportsPreviewFade, sportsTeamResults = sportsTeamResults, sportsFocusPreview = sportsFocusPreview,
        ).clamped()
    }

    companion object {
        fun of(s: AppSettings) = BSettings(
            s.theme.name, s.themeColour.name, s.autoplayOnScroll, s.audioDecoder.name, s.lastChannelOnStart, s.confirmExit,
            s.startOnBoot, s.epgUpdateIntervalHours, s.epgUpdateOnStart, s.epgUpdateOnPlaylistChange, s.epgDaysToKeep,
            s.epgPastDays, s.matchTvLanguage, s.logoOrder.map { it.name }, s.guideOrder.map { it.name },
            s.borrowSiblingGuide, s.hideHeaderChannels, s.showDateTime, s.showPing, s.subtitlesOn, s.subtitleLanguage,
            guideRows = s.guideRows, multiLineGuide = s.multiLineGuide,
            zapLeftRight = s.zapLeftRight, dpadKeys = s.dpadKeys, backToFullScreen = s.backToFullScreen, backToCategories = s.backToCategories, showChannelNumbers = s.showChannelNumbers, clock24h = s.clock24h,
            playerClockMode = s.playerClock.name, showDate = s.showDate, themeLooks = s.themeLooks, guidesOff = s.guidesOff.toList(), topMenuOrder = s.topMenuOrder, topMenuNames = s.topMenuNames, topMenuHidden = s.topMenuHidden.toList(), topMenuStyle = s.topMenuStyle.name, topMenuDim = s.topMenuDim.name, topMenuOpenOnHighlight = s.topMenuOpenOnHighlight, homeHidden = s.homeHidden.toList(), homeOn = s.homeOn, homeOrder = s.homeOrder, logoCountries = s.logoCountries?.toList(), liveSubtitlesOn = s.liveSubtitlesOn, showRecent = s.showRecent, showOverlayRecents = s.showOverlayRecents, showLiveBadge = s.showLiveBadge, showCatchUpCategory = s.showCatchUpCategory, showNavHints = s.showNavHints, showCategoryCounts = s.showCategoryCounts, railHoldJump = s.railHoldJump, railHoldSides = s.railHoldSides, genreGroups = s.genreGroups, autoGuide = s.autoGuide, autoGuideCountry = s.autoGuideCountry, onlineSubs = s.onlineSubs, globalGroups = s.globalGroups, groupsAbovePlaylists = s.groupsAbovePlaylists, subtitleBackground = s.subtitleBackground, timeshiftMinutes = s.timeshiftMinutes, bufferSeconds = s.bufferSeconds, audioDelayMs = s.audioDelayMs, favouritesPerPlaylist = s.favouritesPerPlaylist, customColours = s.customColours, railOtherPlaylists = s.railOtherPlaylists, autoHideMenu = s.autoHideMenu, railOpenOnFocus = s.railOpenOnFocus, dateMonthFirst = s.dateFormat.monthFirst, dateFormat = s.dateFormat.name, clock12Colon = s.clock12Colon, categoriesAz = s.categoriesAz, wideGuideNames = s.channelWidth == org.imdtv.iptvtv.data.settings.ChannelWidth.XLARGE, channelWidth = s.channelWidth.name, markPlaying = s.markPlaying, playlistInPlayer = s.playlistInPlayer, playlistInGuide = s.playlistInGuide, railDocked = s.railDocked, multiPip = s.multiLayout == org.imdtv.iptvtv.data.settings.MultiLayout.PIP, multiLayout = s.multiLayout.name, multiFrame = s.multiFrame, autoplayNext = s.autoplayNext, externalPlayer = s.externalPlayer, videoAspect = s.videoAspect.name, vodTwoRows = s.vodTwoRows, titleSize = s.titleSize.name, logoSize = s.logoSize.name, vodTitleSize = s.vodTitleSize.name, epgTextSize = s.epgTextSize.name, guideDisplay = s.guideDisplay.name, vodSort = s.vodSort.name, parentalOn = s.parentalOn, parentalPin = s.parentalPin, parentalWord = s.parentalWord, ageLimit = s.ageLimit.name, unlockFor = s.unlockFor.name, lockUnrated = s.lockUnrated, lockSettings = s.lockSettings, catchUpOn = s.catchUpOn, holdBackOther = s.holdBackOther, holdBackToPlaying = s.holdBackToPlaying, guideTimeoutMin = (s.guideTimeoutSec + 59) / 60, guideTimeoutSec = s.guideTimeoutSec, descScrollSec = s.descScrollSec, infoBarSec = s.infoBarSec, favouritesSortBy = s.favouritesSortBy?.name,
            updateSpeed = s.updateSpeed.name, leftHoldCatchUp = s.leftHoldCatchUp, wrapChannelList = s.wrapChannelList, reminderSwitch = s.reminderSwitch,
            voiceSearch = s.voiceSearch,
            logoEven = s.logoEven, logoLeft = s.logoLeft, openGuidesAll = s.openGuidesAll, vodUnwatchedFavs = s.vodUnwatchedFavs, tmdbDetails = s.tmdbDetails,
            backupNas = s.backupNas,
            backupTo = s.backupTo.name,
            upToPreview = s.upToPreview, backLastChannel = s.backLastChannel,
            continueEpisode = s.continueEpisode, multiNames = s.multiNames, tmdbTag = s.tmdbTag, oneDownload = s.oneDownload,
            arrowsSkip = s.arrowsSkip, playerTags = s.playerTags, playerDescription = s.playerDescription, whatsNewOn = s.whatsNewOn, channelTiles = s.channelTiles, simpleMode = s.simpleMode, introDb = s.introDb, playlistColours = s.playlistColours, homeChannels = s.homeChannels, appFont = s.appFont, askFromStart = s.askFromStart, doubleBackExit = s.doubleBackExit, updateCheck = s.updateCheck, numberPerCategory = s.numberPerCategory, continueFirst = s.continueFirst, continueWide = s.continueWide, allChannels = s.allChannels, sportsFollowedOnly = s.sportsFollowedOnly, startOnFavourite = s.startOnFavourite, headerSize = s.headerSize.name, previewFade = s.previewFade, themeDark = s.themeDark, guideKinds = s.guideOrder.map { it.name },
            removeNameSymbols = s.removeNameSymbols, capitaliseNames = s.capitaliseNames, mergeChannels = s.mergeChannels, mergeAcross = s.mergeAcross, mergeBy = s.mergeBy.name,
            recordingOn = s.recordingOn, recordButtons = s.recordButtons, recordTo = s.recordTo.name, shiftTo = s.shiftTo.name, startEarlyMin = s.startEarlyMin, endLateMin = s.endLateMin,
            keepAwake = s.keepAwake, smbServer = s.smbServer, smbShare = s.smbShare, smbFolder = s.smbFolder, smbUser = s.smbUser, playlistUpdateHours = s.playlistUpdateHours, serverUpdateHours = s.serverUpdateHours, serverUpdateOnStart = s.serverUpdateOnStart, multiAddTile = s.multiAddTile, playlistUpdateOnStart = s.playlistUpdateOnStart, vodAudioLanguage = s.vodAudioLanguage, remoteButtons = s.remoteButtons, numberButtonsForChannels = s.numberButtonsForChannels,
            sportsTab = s.sportsTab, vodTabs = s.vodTabs, vodAllOneList = s.vodAllOneList, vodTidyTitles = s.vodTidyTitles, vodRecentlyAdded = s.vodRecentlyAdded, vodTrending = s.vodTrending, vodAutoLibrary = s.vodAutoLibrary, vodAutoLibraryAll = s.vodAutoLibraryAll, spoilerFree = s.spoilerFree, okFullScreen = s.okFullScreen, sportsReminders = s.sportsReminders, matchFrameRate = s.matchFrameRate, skipForwardS = s.skipForwardS, skipBackS = s.skipBackS, mediaKeysSkip = s.mediaKeysSkip, homeLive = s.homeLive, homeVod = s.homeVod, nameGuideAuto = s.nameGuideAuto, sports = s.sports.toList(), sportsSport = s.sportsSport, sportsLeagues = s.sportsLeagues.toList(), homeSportCats = s.homeSportCats.toList(),
            sportsTeams = s.sportsTeams.toList(), sportsPreviewFade = s.sportsPreviewFade, sportsTeamResults = s.sportsTeamResults, sportsFocusPreview = s.sportsFocusPreview,
        )
    }
}

/** Settings that got a new name (or were split), old to new. */
private val RENAMED = listOf("playerClock" to "playerClockMode", "guideLogos" to "guideDisplay", "dateMonthFirst" to "dateFormat", "wideGuideNames" to "channelWidth",
    "multiPip" to "multiLayout", "guideOrder" to "guideKinds", "playlistUpdateHours" to "serverUpdateHours", "guideTimeoutMin" to "guideTimeoutSec")

/** Notes in [BSettings.named] which settings the JSON has. */
internal object NamedSettings : kotlinx.serialization.json.JsonTransformingSerializer<BSettings>(BSettings.serializer()) {
    override fun transformDeserialize(element: kotlinx.serialization.json.JsonElement) =
        kotlinx.serialization.json.JsonObject(element.jsonObject + ("named" to kotlinx.serialization.json.JsonArray(element.jsonObject.keys.map(::JsonPrimitive))))
}

private fun guideKindsOf(names: List<String>) = names.mapNotNull { n -> GuideKind.entries.find { it.name == n } }.distinct()

private val backupJson = Json { ignoreUnknownKeys = true; prettyPrint = true; encodeDefaults = true }

fun encodeBackup(b: Backup): String = backupJson.encodeToString(Backup.serializer(), b)

/** The version is read before the body, so a newer file is named as such even when its shape has changed. */
fun decodeBackup(s: String): Backup {
    val tree = try {
        backupJson.parseToJsonElement(s).jsonObject
    } catch (e: SerializationException) {
        throw BackupException("Not a readable backup file", R.string.set_b_backup_unreadable)
    } catch (e: IllegalArgumentException) {
        throw BackupException("Not a readable backup file", R.string.set_b_backup_unreadable)
    }
    val version = (tree["version"] as? JsonPrimitive)?.intOrNull ?: throw BackupException("Not a readable backup file", R.string.set_b_backup_unreadable)
    if (version > BACKUP_VERSION) throw BackupException("This backup was made by a newer version of the app", R.string.set_b_backup_newer)
    return try {
        backupJson.decodeFromJsonElement(Backup.serializer(), tree)
    } catch (e: SerializationException) {
        throw BackupException("Not a readable backup file", R.string.set_b_backup_unreadable)
    } catch (e: IllegalArgumentException) {
        throw BackupException("Not a readable backup file", R.string.set_b_backup_unreadable)
    }
}

/** Xtream and Stalker (MAC) always; M3U when its backed-up address had its login taken out. */
fun needsLogin(p: BPlaylist) = p.username == null && ( p.type == org.imdtv.iptvtv.data.db.ProviderType.XTREAM.name || p.type == org.imdtv.iptvtv.data.db.ProviderType.STALKER.name ||
    (p.type == org.imdtv.iptvtv.data.db.ProviderType.M3U.name && org.imdtv.iptvtv.data.security.hasLoginPlaceholders(p.url)))
