package org.imdtv.iptvtv.player

import kotlin.math.roundToInt

/** What the playing stream is, as far as the player knows; null = not known (yet). */
/** [measuredFrameRate]: timed from the first frames when the stream doesn't say ([frameRate] null); used by Match frame rate (#100), not the badges. */
data class StreamFormats(val height: Int?, val frameRate: Float?, val audioChannels: Int?, val measuredFrameRate: Float? = null) {
    companion object { val UNKNOWN = StreamFormats(null, null, null) }
}

/** Overlay badges (spec §4.2): resolution, frame rate, audio layout — unknowns left out. */
/** By height only, so widescreen crops count as their source (#91): 1920x800 is FULL HD, 3840x1600 is 4K; 2560x1440 stays FULL HD. */
fun resolutionLabel(height: Int): String = when { height < 720 -> "SD"; height == 720 -> "HD"; height <= 1440 -> "FULL HD"; else -> "4K" }

fun badges(f: StreamFormats): List<String> = listOfNotNull(
    f.height?.let(::resolutionLabel),
    f.frameRate?.let { "${it.roundToInt()} FPS" },
    when (f.audioChannels) { 1 -> "MONO"; 2 -> "STEREO"; 6 -> "5.1"; 8 -> "7.1"; else -> null },
)

/** Frames per second from presentation timestamps (µs) in decode order: the median gap, so a skipped or doubled frame doesn't count. */
fun frameRateFrom(pts: LongArray): Float? {
    val gaps = pts.sorted().zipWithNext { a, b -> b - a }.filter { it > 0 }.sorted()
    val mid = gaps.getOrNull(gaps.size / 2) ?: return null
    return 1_000_000f / mid
}
