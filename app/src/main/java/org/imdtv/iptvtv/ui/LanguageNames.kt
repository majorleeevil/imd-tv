package org.imdtv.iptvtv.ui

import android.content.res.Resources
import org.imdtv.iptvtv.R
import org.imdtv.iptvtv.data.catalogue.languageOf
import java.util.Locale

/** languageOf's English name ("German", "Nordic", "Other"), in the app's language. */
internal fun languageName(english: String, res: Resources): String {
    val locale = res.configuration.locales[0]
    return when (english) {
        "Other" -> res.getString(R.string.pl_other)
        "Nordic" -> res.getString(R.string.lang_nordic)
        "Ex-Yugoslavia" -> res.getString(R.string.lang_ex_yugoslavia)
        "Latin America" -> Locale("", "419").getDisplayCountry(locale)
        "Africa" -> Locale("", "002").getDisplayCountry(locale)
        "Asia" -> Locale("", "142").getDisplayCountry(locale)
        else -> ISO_LANGUAGES[english]?.getDisplayLanguage(locale)?.replaceFirstChar { it.titlecase(locale) } ?: english
    }
}
private val ISO_LANGUAGES: Map<String, Locale> by lazy { Locale.getISOLanguages().map { Locale(it) }.associateBy { it.getDisplayLanguage(Locale.ENGLISH) } + ("Filipino" to Locale("fil")) + ("Norwegian" to Locale("no")) }

/** A category's country as detectCategory stores it, in the app's language; one that is only a language, alphabet or region by that. */
internal fun countryName(code: String?, res: Resources): String {
    val locale = res.configuration.locales[0]
    return when {
        code?.startsWith("script:") == true -> Locale.Builder().setScript(code.removePrefix("script:")).build().getDisplayScript(locale)
        // "AR|" is every Arab country's, and Kurdistan has no code of its own.
        code == null || ':' in code || code == "SA" || code == "KU" -> languageName(languageOf(code), res)
        else -> Locale("", code).getDisplayCountry(locale)
    }
}
