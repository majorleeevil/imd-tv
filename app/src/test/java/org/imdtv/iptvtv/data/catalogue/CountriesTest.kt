package org.imdtv.iptvtv.data.catalogue

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CountriesTest {
    @Test fun prefixes() = mapOf(
        "UK| ENTERTAINMENT" to "GB", "UK | SPORTS" to "GB", "GB: News" to "GB", "US | NEWS" to "US", "USA - Movies" to "US",
        "DE: Sport" to "DE", "4K-AR Movies" to "SA", "AR| MBC" to "SA", "ARAB | Kids" to "SA", "FR| Cinéma" to "FR",
        "|IN| Hindi" to "IN", "[PL] Filmy" to "PL", "CY| Sports" to "CY", "EXYU: Sport" to "region:Ex-Yugoslavia", "SK| Šport" to "SK",
    ).forEach { (name, code) -> assertEquals(name, code, detectCountry(name)) }

    @Test fun scripts() {
        assertEquals("script:Arab", detectCountry("قنوات رياضية"))
        assertEquals("script:Cyrl", detectCountry("Кино"))
        assertEquals("script:Grek", detectCountry("Ταινίες"))
    }

    /** #123: "EU| SCHWEIZ" had no country, so Switzerland was missing from Languages & countries. */
    @Test fun regionThenCountryName() = mapOf(
        "EU| SCHWEIZ" to "CH", "EU | Suisse" to "CH", "EU: FRANCE SPORT" to "FR", "EU| ÖSTERREICH" to "AT", "EU| UNITED KINGDOM" to "GB",
    ).forEach { (name, code) -> assertEquals(name, code, detectCountry(name)) }

    @Test fun regionWithoutCountryName() = listOf("EU| SPORTS", "EU| FRANCEINFO TV", "EUROSPORT").forEach { assertNull(it, detectCountry(it)) }

    @Test fun noCountry() = listOf("Sports", "Movies 2024", "Kids", "UKTV Play", "USA Network").forEach { assertNull(it, detectCountry(it)) }

    @Test fun cyprusIsGreekNotOther() {
        assertEquals("Greek", languageOf(detectCountry("CY| Cytavision")))
        assertFalse(matchesLanguage(detectCountry("CY| Cytavision"), "English"))
    }

    @Test fun languages() {
        assertEquals("English", languageOf("GB")); assertEquals("English", languageOf("US"))
        assertEquals("Arabic", languageOf("SA")); assertEquals("Arabic", languageOf("script:Arab")); assertEquals("Other", languageOf(null))
    }

    @Test fun labels() {
        assertEquals("United Kingdom", countryLabel("GB"))
        assertEquals("Arabic script", countryLabel("script:Arab"))
        assertEquals("Other", countryLabel(null))
    }

    @Test fun languageWords() {
        assertEquals("lang:English", detectCountry("ENGLISH SERIES ⁴ᴷ"))
        assertEquals("lang:English", detectCountry("English Kids"))
        assertEquals("lang:Turkish", detectCountry("TURKISH ATV SERIES"))
        assertEquals("GB", detectCountry("UK| ENGLISH MOVIES")) // a country prefix wins
        assertNull(detectCountry("NETFLIX SERIES"))
        assertEquals("English", languageOf("lang:English"))
        assertEquals("Any country", countryLabel("lang:English"))
    }

    @Test fun matchesTvLanguage() {
        assertTrue(matchesLanguage("GB", "English"))
        assertTrue(matchesLanguage("lang:English", "English"))
        assertTrue(matchesLanguage(null, "English")) // no language detected: keep it
        assertFalse(matchesLanguage("SA", "English"))
        assertFalse(matchesLanguage("lang:Turkish", "English"))
    }

    @Test fun englishCountries() {
        assertEquals(setOf("GB", "US", "CA", "AU", "IE", "NZ"), countriesOfLanguage("English"))
        assertEquals(emptySet<String>(), countriesOfLanguage("Klingon"))
    }

    private fun categories(vararg cases: Pair<String, String?>) = cases.forEach { (name, code) -> assertEquals(name, code, detectCategory(name)) }

    /** A code that is short for a topic ("HR| HORSE RACING" was hidden as Croatian), or whose name says another country. */
    @Test fun codesThatMeanSomethingElse() = categories(
        "HR| HORSE RACING HD/4K" to null, "CS| CHRISTMAS ᴿᴬᵂ" to null, "TS| TENNIS TV PPV" to null, "HR| HRT SPORT" to "HR", "CS| FILMY" to "CZ",
        "CH| CHINA" to "CN", "CH| SWITZERLAND HD/4K" to "CH", "AR| ARGENTINA" to "AR", "AR| MBC" to "SA", "SA| SOUTH AFRICA" to "ZA", "AF| AFRICA" to "region:Africa",
        "UK| SPAIN LA LIGA PPV" to "GB", "UK| IRELAND HD/4K" to "IE", "FR| CANAL+ AFRICA" to "FR",
        // Seen at a provider (1 Jan):
        "UK| UKRAINE HD/4K" to "UA", "MA| MALTA ᴴᴰ" to "MT", "BH| BOSNIA ⱽᴵᴾ ᴿᴬᵂ" to "BA", "AG| AFGHANISTAN HD/4K" to "AF", "CG| MONTENEGRO/CMA GORA ᴿᴬᵂ" to "ME", "SR| SERBIA ᴴᴰ/ᴿᴬᵂ" to "RS", "KU| KURDISH DVB-T ᶠ ᴴᴰ" to "KU",
    )

    @Test fun seenAmongFilms() = categories(
        "QC - FILMS VIEILLE" to "lang:French", "SUOMEN ELOKUVAT" to "lang:Finnish", "VIAPLAY ÍSLANDS KVIKMYNDIR" to "lang:Icelandic", "NORDIC FILM 2022 & OLD" to "region:Nordic", "DE - BOLLYWOOD" to "DE",
        "BE - DOCU-MOVIES (NL)" to "lang:Dutch", "EN - ITALIAN SUB ENG" to "GB", "ASIA MOVIES (MULTI-SUBS)" to null, "MARVEL MOVIES (MULTI)" to null, "NORGE BARN" to "NO", "DANSKE FILM" to "lang:Danish", "QUÉBEC SERIES" to "lang:French", "BULGARIYA SERIAL" to "BG", "TURKSIH SERIES" to "lang:Turkish", "RUSSAIN SERIES" to "lang:Russian", "SOMALIA ARABIC SERIES" to "lang:Arabic", "GREEK ASIATIKES SERIES" to "lang:Greek", "NORSK NRK" to "lang:Norwegian",
        "⁴ᴷ ³⁸⁴⁰ᴾ ᴰᴼᴸᴮʸ ᴬᵁᴰᴵᴼ افلام عربية" to "script:Arab",
    )

    /** A country after another's code that speaks the same. */
    @Test fun countriesOfOneLanguage() = categories(
        "AR| LEBANON 4K ▶ لبنان" to "LB", "AR| EMIRATES LQ ▼ الامارات" to "AE", "AR| IRAQI LQ ▼ العراق" to "IQ", "AR| SAUDI 4K ▶ السعودية" to "SA", "AR| PALESTINE 4K ▶ فلسطين" to "PS", "AR| ALGERIE +6H USA ⎋" to "DZ",
        "AR| NEWS 4K ▶ الاخبار" to "SA", "AR| NETFLIX GERMANY 4K ▶ نتفليكس" to "SA", "AR| KURD LQ ▼ كردستان" to "SA", "DE| SKY SPORT AUSTRIA HD/4K" to "DE",
    )

    /** "ASIA|", "AFR|": the country or language after it, when it's one of that region's. */
    @Test fun regions() = categories(
        "ASIA| PAKISTAN" to "PK", "ASIA| 24/7 INDIA" to "IN", "ASIA| 24/7 INDIAN ACTORS" to "IN", "ASIA| NEPAL" to "NP", "ASIA| 24/7 TELEGU" to "lang:Telugu", "ASIA| GUJARATI/ASSAM" to "lang:Gujarati",
        "ASIA| UK HEVC" to "region:Asia", "ASIA| UK" to "region:Asia", "ASIA| YUPP TV PREMIUM ᴿᴬᵂ" to "region:Asia", "AFR| SOMALIA" to "SO", "AFR| SOMALI TV LIVE ᴴᴰ" to "lang:Somali", "AFR| ETHIOPIA & ERITREA" to "ET",
        "AFR| CANAL+ VIP HD/4K" to "region:Africa", "AFR| ETHOPIA VIP" to "ET", "ASIA| ENGLISH" to "lang:English", "ASIA| 24/7 BANGAL/BANGAL" to "lang:Bengali",
        "LA| GENERAL" to "region:Latin America", "LA| R.DOMINICANA" to "DO", "LA| VENEZULA" to "VE", "LA| PERU" to "PE", "CR| CARIBBEAN AMP" to null, "CR| HAITI" to "HT", "CR| ESPN PLAY PPV" to "CR", "SU| SURINAME 4K" to "lang:Dutch",
        "LATAM| MEXICO" to "MX", "EXYU| BALKAN SKY 24/7 ᴿᴬᵂ" to "region:Ex-Yugoslavia",
    )

    /** One country, several languages: the name says which. Elsewhere it says what the films are, not what they are spoken in. */
    @Test fun aLanguageNamedAfterTheCountry() = categories(
        "IN| TAMIL MOVIES" to "lang:Tamil", "IN| HINDI" to "IN", "IN| MOVIES" to "IN", "CA| FRENCH" to "lang:French", "CA| FRANÇAIS HD" to "lang:French",
        "BE| VLAAMS" to "lang:Dutch", "US| SPANISH" to "lang:Spanish", "UK| PUNJABI" to "lang:Punjabi",
        "PL| TURKISH SERIES" to "PL", "AR| ENGLISH MOVIES" to "SA", "EN| KOREAN SERIES" to "GB", "US| FRENCH OPEN PPV" to "US", "UK| NEWS" to "GB",
        "CA| KIDS FR" to "lang:French", "CA| KIDS EN" to "CA", "CA| GENERAL FR HD" to "lang:French", "BE| SPORT NL" to "lang:Dutch", "FR| CINEMA FR" to "FR", "US| MADE IN IT" to "US",
        "US| LATIN UNIVISION ᴿᴬᵂ ⁶⁰ᶠᵖˢ" to "lang:Spanish", "US| TELEMUNDO NETWORK ᴴᴰ/ᴿᴬᵂ ⁶⁰ᶠᵖˢ" to "lang:Spanish",
    )

    @Test fun flagsAndOtherSeparators() = categories(
        "🇫🇷 Cinéma" to "FR", "Sports 🇬🇧" to "GB", "🇬🇧 UK Sports" to "GB", "★ DE ★ SPORT" to "DE", "┃IT┃ CINEMA" to "IT", "FR • SPORT" to "FR", "NL / SPORT" to "NL",
        "FR » CINEMA" to "FR", "VIP | UK | SPORTS" to "GB", "VOD - FR - Action" to "FR", "MOVIES [DE]" to "DE", "Netflix (ES)" to "ES", "SPORTS | UK" to "GB", "𝐅𝐑| 𝐂𝐈𝐍𝐄𝐌𝐀" to "FR",
    )

    @Test fun codesWithNoSeparator() = categories(
        "UK SPORTS" to "GB", "USA ENTERTAINMENT" to "US", "US MOVIES" to "US", "FR CINEMA" to "FR", "DE SPORT HD" to "DE", "IT MOVIES" to "IT",
        "DE NIRO COLLECTION" to null, "IT CHAPTER TWO" to null, "NO TIME TO DIE" to null, "IN THE CINEMA" to null, "Is It Cake" to null,
    )

    @Test fun countriesAndLanguagesByName() = categories(
        "FRANCE HD" to "FR", "Sports Germany" to "DE", "POLSKA TV" to "PL", "VIP| SOUTH KOREA" to "KR", "AMERICA LATINA" to "region:Latin America", "LATINO" to "lang:Spanish",
        "DEUTSCHE FILME" to "lang:German", "Filme Dublado" to "lang:Portuguese", "NORSK TV" to "lang:Norwegian", "BOLLYWOOD" to "lang:Hindi", "PINOY TV" to "lang:Filipino",
        "NORDIC SPORT" to "region:Nordic", "BALKAN" to "region:Ex-Yugoslavia",
        "TURKISH SERIES ARABIC DUBBED" to "lang:Arabic", "KOREAN DRAMA ENGLISH SUB" to "lang:Korean", "ENGLISH MOVIES WITH ARABIC SUBTITLES" to "lang:English",
    )

    /** Competitions and topics, not where a channel is from. */
    @Test fun eventsHaveNoCountry() = categories(
        "FRENCH OPEN" to null, "SPANISH GP" to null, "Africa Cup of Nations" to null, "MUAY THAI" to null, "AMERICAN FOOTBALL" to null, "INDIANA JONES COLLECTION" to null,
        "ENGLISH PREMIER LEAGUE" to null, "4K| ᵁᴴᴰ ³⁸⁴⁰ᴾ" to null, "8K| SPORT ON AIR ⁸ᴷ" to null, "MOVIES (HD)" to null, "NETFLIX SERIES" to null, "24/7 | VIP" to null,
    )

    /** One alphabet, several languages: letters only one of them has. */
    @Test fun alphabets() {
        fun lang(s: String) = languageOf(detectCategory(s))
        assertEquals("Persian", lang("فیلم های ایرانی پخش")); assertEquals("Urdu", lang("ڈرامے")); assertEquals("Arabic", lang("أفلام عربية"))
        assertEquals("Ukrainian", lang("Українські фільми")); assertEquals("Russian", lang("Русские фильмы")); assertEquals("Serbian", lang("Филмови, вести и ђаци"))
        assertEquals("Japanese", lang("日本のアニメ")); assertEquals("Chinese", lang("中文电影"))
    }

    private fun tv(tag: String) = tvLanguage(java.util.Locale.forLanguageTag(tag))

    /** Android names these languages differently: a Norwegian TV hid everything Norwegian. */
    @Test fun tvLanguages() {
        mapOf("en-GB" to "English", "nb-NO" to "Norwegian", "nn-NO" to "Norwegian", "no-NO" to "Norwegian", "fil-PH" to "Filipino", "tl-PH" to "Filipino", "ckb-IQ" to "Kurdish",
            "bs-BA" to "Bosnian", "nl-BE" to "Dutch", "pa-IN" to "Punjabi", "kk-KZ" to "Kazakh", "zh-TW" to "Chinese", "yue-HK" to "Chinese", "iw-IL" to "Hebrew", "ro-MD" to "Romanian",
            // No categories are in these: the country's main language.
            "cy-GB" to "English", "ga-IE" to "English", "lb-LU" to "French", "zu-ZA" to "English",
        ).forEach { (tag, language) -> assertEquals(tag, language, tv(tag)) }
    }

    /** Every TV keeps its own country, in any language Android offers for it. */
    @Test fun everyTvKeepsItsOwnCountry() = listOf("nb-NO", "nl-BE", "fr-BE", "de-BE", "fr-CA", "en-CA", "fr-CH", "it-CH", "de-CH", "ta-IN", "te-IN", "pa-IN", "ca-ES", "eu-ES", "gl-ES",
        "cy-GB", "ga-IE", "bs-BA", "hr-BA", "sr-ME", "kk-KZ", "ru-KZ", "be-BY", "sv-FI", "af-ZA", "zu-ZA", "fa-AF", "ps-AF", "zh-SG", "ms-SG", "sw-KE", "lb-LU", "ckb-IQ", "fil-PH", "es-AR", "uz-UZ",
    ).forEach { assertTrue(it, matchesLanguage(it.takeLast(2), tv(it))) }

    @Test fun severalLanguages() {
        assertTrue(matchesLanguage("BE", "Dutch")); assertTrue(matchesLanguage("BE", "French")); assertFalse(matchesLanguage("BE", "English"))
        assertTrue("Croatian TVs keep ex-Yugoslavia", matchesLanguage(detectCategory("EXYU| SPORT"), "Croatian")); assertFalse(matchesLanguage(detectCategory("EXYU| SPORT"), "English"))
        assertTrue(matchesLanguage("region:Nordic", "Swedish")); assertFalse(matchesLanguage("region:Nordic", "Polish"))
        assertFalse("a Spanish TV isn't shown the United States", matchesLanguage("US", "Spanish"))
    }

    /** Names of channels and films stay strict: most words in them say nothing about the country. */
    @Test fun channelNamesStayStrict() = listOf("France 24", "UK Gold", "DE NIRO", "Sports Germany", "USA Network", "Fox (US)").forEach { assertNull(it, detectCountry(it)) }
}
