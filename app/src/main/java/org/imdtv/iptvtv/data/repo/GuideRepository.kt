package org.imdtv.iptvtv.data.repo

import org.imdtv.iptvtv.data.db.AppDatabase
import org.imdtv.iptvtv.data.db.ChannelEntity
import org.imdtv.iptvtv.data.db.ProgrammeEntity
import org.imdtv.iptvtv.data.db.SQL_CHUNK
import org.imdtv.iptvtv.data.epg.effectiveOffsetMinutes

/** A programme on a channel's own clock (EPG offset already applied). */
data class GuideProgramme(val title: String, val desc: String?, val episodeNum: String?, val start: Long, val stop: Long, val ageRating: Int? = null)

/**
 * Channel name as guide (flchamp89, 8 Dec): event channels (ESPN+, Big Ten+, …) carry the event in their name and have no guide.
 * The event part: what follows the first ':' or '|' (the name itself when there's none).
 */
fun nameGuideTitle(name: String): String {
    val i = name.indexOfFirst { it == ':' || it == '|' }
    return name.substring(i + 1).trim().ifEmpty { name.trim() }.takeIf { i in 1..24 } ?: name.trim()
}

private val EVENT_HINT = Regex("""\b\d{1,2}[:.]\d{2}\b|\b\d{1,2}\s?(am|pm)\b|\b\d{1,2}/\d{1,2}\b| (vs?\.?|@) """, RegexOption.IGNORE_CASE)

/** The event title of a name that looks like an event ("ESPN+ 07: Duke vs UNC 7:00 PM"), or null. */
fun eventTitle(name: String): String? {
    val i = name.indexOfFirst { it == ':' || it == '|' }
    if (i !in 1..24) return null
    val rest = name.substring(i + 1).trim()
    return rest.takeIf { it.length > 3 && EVENT_HINT.containsMatchIn(it) }
}

class GuideRepository(private val db: AppDatabase,
                      /** A channel without guide data shown with its name as the programme, or null for none. */
                      private val nameGuide: suspend (ChannelEntity) -> String? = { null }) {
    /** Programmes overlapping [from, to) per channel id, in start order. Unlinked channels are absent. */
    suspend fun programmes(providerId: Long, channels: List<ChannelEntity>, from: Long, to: Long): Map<Long, List<GuideProgramme>> {
        val links = channels.map { it.id }.chunked(SQL_CHUNK).flatMap { db.epgDao().linksFor(it) }.associateBy { it.channelId }
        val sources = db.epgDao().sources(providerId).associateBy { it.id }
        val offsets = channels.mapNotNull { c ->
            val l = links[c.id] ?: return@mapNotNull null
            val s = sources[l.sourceId] ?: return@mapNotNull null
            c.id to (ProgrammeEntity.key(l.sourceId, l.xmltvId) to effectiveOffsetMinutes(c, s) * MIN)
        }.toMap()
        if (offsets.isEmpty()) return withNames(channels, emptyMap(), from, to)
        val slack = offsets.values.maxOf { kotlin.math.abs(it.second) }
        val byKey = offsets.values.map { it.first }.distinct().chunked(SQL_CHUNK)
            .flatMap { db.programmeDao().window(it, from - slack, to + slack) }
            .groupBy { it.epgChannelKey }
        return withNames(channels, offsets.mapValues { (_, ko) ->
            val (key, off) = ko
            byKey[key].orEmpty().map { GuideProgramme(it.title, it.desc, it.episodeNum, it.start + off, it.stop + off, it.ageRating) }
                .filter { it.stop > from && it.start < to }
                .sortedBy { it.start }
        }, from, to)
    }

    /** Channels with nothing in the window that use their name as guide: one programme per day, so the header has a title. */
    private suspend fun withNames(channels: List<ChannelEntity>, found: Map<Long, List<GuideProgramme>>, from: Long, to: Long): Map<Long, List<GuideProgramme>> {
        val extra = channels.filter { found[it.id].isNullOrEmpty() }.mapNotNull { ch ->
            val title = nameGuide(ch) ?: return@mapNotNull null
            val day0 = java.util.Calendar.getInstance().apply { timeInMillis = from; set(java.util.Calendar.HOUR_OF_DAY, 0); set(java.util.Calendar.MINUTE, 0); set(java.util.Calendar.SECOND, 0); set(java.util.Calendar.MILLISECOND, 0) }.timeInMillis
            ch.id to generateSequence(day0) { it + DAY }.takeWhile { it < to }.map { GuideProgramme(title, ch.name, null, it, it + DAY) }.toList()
        }
        return if (extra.isEmpty()) found else found + extra
    }

    private companion object { const val MIN = 60_000L; const val DAY = 24 * 60 * MIN }
}
