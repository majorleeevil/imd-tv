package org.imdtv.iptvtv.data.catalogue

/** Country / language detection from provider category names (spec §3). */

/** [guides] false: only for detection (hiding by language); not a country whose epgshare guides a TV in that language gets. */
private class Country(val label: String, val language: String, val guides: Boolean = true)

/** What else a country's TV is in: TVs in these keep its categories too, and a category naming one ("IN| TAMIL") is in that one. */
private val ALSO: Map<String, Set<String>> = mapOf(
    "BE" to setOf("Dutch", "German"), "CH" to setOf("French", "Italian"), "CA" to setOf("French"), "LU" to setOf("German"), "FI" to setOf("Swedish"), "CY" to setOf("Turkish"),
    "IN" to setOf("Tamil", "Telugu", "Malayalam", "Kannada", "Marathi", "Gujarati", "Punjabi", "Bengali", "Urdu"), "PK" to setOf("Punjabi", "Pashto"), "AF" to setOf("Persian"),
    "LK" to setOf("Tamil"), "SG" to setOf("Chinese", "Malay", "Tamil"), "MY" to setOf("Chinese", "Tamil"), "IQ" to setOf("Kurdish"), "IL" to setOf("Arabic"),
    "BA" to setOf("Bosnian", "Croatian"), "XK" to setOf("Serbian"), "KZ" to setOf("Kazakh"), "BY" to setOf("Belarusian"), "ZA" to setOf("Afrikaans"), "KE" to setOf("Swahili"),
)

/** Regions providers sort by, and the languages of their channels; stored as "region:Nordic". */
private val REGIONS: Map<String, Set<String>> = mapOf(
    "Ex-Yugoslavia" to setOf("Serbian", "Croatian", "Bosnian", "Slovenian", "Macedonian"),
    "Nordic" to setOf("Swedish", "Norwegian", "Danish", "Finnish", "Icelandic"),
    "Latin America" to setOf("Spanish", "Portuguese"),
    "Africa" to setOf("French", "English", "Arabic", "Portuguese", "Swahili", "Somali", "Amharic", "Afrikaans"),
    "Asia" to setOf("Chinese", "Japanese", "Korean", "Thai", "Vietnamese", "Indonesian", "Malay", "Filipino", "Hindi", "Urdu", "Bengali", "Punjabi", "Tamil", "Telugu", "Malayalam", "Kannada", "Marathi", "Gujarati", "Pashto", "Sinhala", "Nepali", "Burmese", "Khmer", "Mongolian"),
)

private val COUNTRIES: Map<String, Country> = buildMap {
    fun add(language: String, vararg pairs: Pair<String, String>) = pairs.forEach { (code, label) -> put(code, Country(label, language)) }
    fun more(language: String, vararg pairs: Pair<String, String>) = pairs.forEach { (code, label) -> put(code, Country(label, language, guides = false)) }
    add("English", "GB" to "United Kingdom", "US" to "United States", "CA" to "Canada", "AU" to "Australia", "IE" to "Ireland", "NZ" to "New Zealand")
    add("Arabic", "SA" to "Arabic", "AE" to "United Arab Emirates", "EG" to "Egypt", "QA" to "Qatar", "KW" to "Kuwait", "MA" to "Morocco",
        "DZ" to "Algeria", "TN" to "Tunisia", "LB" to "Lebanon", "JO" to "Jordan", "IQ" to "Iraq", "SY" to "Syria", "OM" to "Oman",
        "BH" to "Bahrain", "YE" to "Yemen", "LY" to "Libya", "SD" to "Sudan")
    add("French", "FR" to "France", "BE" to "Belgium")
    add("German", "DE" to "Germany", "AT" to "Austria", "CH" to "Switzerland")
    add("Spanish", "ES" to "Spain", "MX" to "Mexico")
    more("Spanish", "AR" to "Argentina", "NI" to "Nicaragua", "PR" to "Puerto Rico")
    add("Portuguese", "PT" to "Portugal", "BR" to "Brazil")
    add("Italian", "IT" to "Italy")
    add("Dutch", "NL" to "Netherlands")
    add("Polish", "PL" to "Poland")
    add("Turkish", "TR" to "Turkey")
    add("Hindi", "IN" to "India")
    add("Urdu", "PK" to "Pakistan")
    add("Bengali", "BD" to "Bangladesh")
    add("Persian", "IR" to "Iran")
    add("Russian", "RU" to "Russia")
    add("Ukrainian", "UA" to "Ukraine")
    add("Greek", "GR" to "Greece")
    add("Swedish", "SE" to "Sweden")
    add("Norwegian", "NO" to "Norway")
    add("Danish", "DK" to "Denmark")
    add("Finnish", "FI" to "Finland")
    add("Romanian", "RO" to "Romania")
    add("Albanian", "AL" to "Albania")
    add("Serbian", "RS" to "Serbia")
    add("Croatian", "HR" to "Croatia")
    add("Bulgarian", "BG" to "Bulgaria")
    add("Hungarian", "HU" to "Hungary")
    add("Czech", "CZ" to "Czechia")
    add("Hebrew", "IL" to "Israel")
    add("Chinese", "CN" to "China")
    add("Japanese", "JP" to "Japan")
    add("Korean", "KR" to "South Korea")
    add("Thai", "TH" to "Thailand")
    // Detection only (see Country.guides): so "Match TV language" hides them instead of keeping them as "Other".
    more("English", "ZA" to "South Africa", "NG" to "Nigeria", "KE" to "Kenya", "JM" to "Jamaica")
    more("Spanish", "CO" to "Colombia", "CL" to "Chile", "PE" to "Peru", "VE" to "Venezuela", "EC" to "Ecuador", "UY" to "Uruguay",
        "PY" to "Paraguay", "BO" to "Bolivia", "CR" to "Costa Rica", "DO" to "Dominican Republic", "GT" to "Guatemala", "HN" to "Honduras",
        "SV" to "El Salvador", "PA" to "Panama", "CU" to "Cuba")
    more("Arabic", "PS" to "Palestine")
    more("French", "LU" to "Luxembourg", "SN" to "Senegal", "CI" to "Ivory Coast", "HT" to "Haiti")
    more("Greek", "CY" to "Cyprus")
    more("Albanian", "XK" to "Kosovo")
    more("Serbian", "ME" to "Montenegro", "BA" to "Bosnia and Herzegovina")
    more("Romanian", "MD" to "Moldova")
    more("Russian", "BY" to "Belarus", "KZ" to "Kazakhstan")
    more("Chinese", "HK" to "Hong Kong", "TW" to "Taiwan")
    more("English", "SG" to "Singapore", "GH" to "Ghana", "UG" to "Uganda", "ZW" to "Zimbabwe", "TT" to "Trinidad and Tobago")
    more("French", "CM" to "Cameroon")
    more("Portuguese", "AO" to "Angola", "MZ" to "Mozambique")
    more("Swahili", "TZ" to "Tanzania")
    more("Uzbek", "UZ" to "Uzbekistan")
    more("Mongolian", "MN" to "Mongolia")
    more("Khmer", "KH" to "Cambodia")
    more("Burmese", "MM" to "Myanmar")
    more("Slovak", "SK" to "Slovakia")
    more("Slovenian", "SI" to "Slovenia")
    more("Macedonian", "MK" to "North Macedonia")
    more("Lithuanian", "LT" to "Lithuania")
    more("Latvian", "LV" to "Latvia")
    more("Estonian", "EE" to "Estonia")
    more("Icelandic", "IS" to "Iceland")
    more("Maltese", "MT" to "Malta")
    more("Armenian", "AM" to "Armenia")
    more("Georgian", "GE" to "Georgia")
    more("Azerbaijani", "AZ" to "Azerbaijan")
    more("Kurdish", "KU" to "Kurdistan")
    more("Pashto", "AF" to "Afghanistan")
    more("Filipino", "PH" to "Philippines")
    more("Indonesian", "ID" to "Indonesia")
    more("Malay", "MY" to "Malaysia")
    more("Vietnamese", "VN" to "Vietnam")
    more("Somali", "SO" to "Somalia")
    more("Amharic", "ET" to "Ethiopia")
    more("Sinhala", "LK" to "Sri Lanka")
    more("Nepali", "NP" to "Nepal")
}

private val ALIASES = mapOf("UK" to "GB", "USA" to "US", "AR" to "SA", "ARAB" to "SA", "KSA" to "SA", "UAE" to "AE", "EN" to "GB",
    "EXYU" to "region:Ex-Yugoslavia", "YU" to "region:Ex-Yugoslavia", "CYP" to "CY", "LAT" to "region:Latin America", "LATN" to "region:Latin America", "LA" to "region:Latin America", "AFR" to "region:Africa", "ASIA" to "region:Asia", "QC" to "lang:French",
    // Language codes, and countries' three letters.
    "CS" to "CZ", "DA" to "DK", "EL" to "GR", "HE" to "IL", "JA" to "JP", "KO" to "KR", "ZH" to "CN", "HI" to "IN", "FA" to "IR", "SQ" to "AL", "UR" to "PK", "SP" to "ES",
    "FRA" to "FR", "GER" to "DE", "DEU" to "DE", "AUT" to "AT", "SUI" to "CH", "ITA" to "IT", "ESP" to "ES", "SPA" to "ES", "POR" to "PT", "BRA" to "BR", "NED" to "NL", "HOL" to "NL",
    "BEL" to "BE", "POL" to "PL", "TUR" to "TR", "GRE" to "GR", "SWE" to "SE", "NOR" to "NO", "DEN" to "DK", "FIN" to "FI", "ROM" to "RO", "ROU" to "RO", "ALB" to "AL", "BUL" to "BG",
    "HUN" to "HU", "CZE" to "CZ", "SVK" to "SK", "RUS" to "RU", "UKR" to "UA", "ISR" to "IL", "IND" to "IN", "PAK" to "PK", "CAN" to "CA", "AUS" to "AU", "MEX" to "MX", "ARG" to "AR",
    "JPN" to "JP", "KOR" to "KR", "CHN" to "CN",
    "CG" to "ME", "SR" to "RS", "IRL" to "IE", "SRB" to "RS", "CRO" to "HR", "SLO" to "SI", "BIH" to "BA", "MKD" to "MK")

/** ISO 15924 tag → (script label, language). */
private val SCRIPTS: Map<Character.UnicodeScript, Triple<String, String, String>> = mapOf(
    Character.UnicodeScript.ARABIC to Triple("Arab", "Arabic", "Arabic"),
    Character.UnicodeScript.CYRILLIC to Triple("Cyrl", "Cyrillic", "Russian"),
    Character.UnicodeScript.GREEK to Triple("Grek", "Greek", "Greek"),
    Character.UnicodeScript.HEBREW to Triple("Hebr", "Hebrew", "Hebrew"),
    Character.UnicodeScript.HAN to Triple("Hani", "Chinese", "Chinese"),
    Character.UnicodeScript.HIRAGANA to Triple("Jpan", "Japanese", "Japanese"),
    Character.UnicodeScript.KATAKANA to Triple("Jpan", "Japanese", "Japanese"),
    Character.UnicodeScript.HANGUL to Triple("Hang", "Korean", "Korean"),
    Character.UnicodeScript.THAI to Triple("Thai", "Thai", "Thai"),
    Character.UnicodeScript.DEVANAGARI to Triple("Deva", "Devanagari", "Hindi"),
    Character.UnicodeScript.BENGALI to Triple("Beng", "Bengali", "Bengali"),
    Character.UnicodeScript.TAMIL to Triple("Taml", "Tamil", "Tamil"),
    Character.UnicodeScript.GURMUKHI to Triple("Guru", "Gurmukhi", "Punjabi"),
    Character.UnicodeScript.ARMENIAN to Triple("Armn", "Armenian", "Armenian"),
    Character.UnicodeScript.GEORGIAN to Triple("Geor", "Georgian", "Georgian"),
)
private val SCRIPT_BY_TAG = SCRIPTS.values.associateBy { it.first }

private val NOISE = Regex("^(?:4K|UHD|FHD|HD)\\s*[-|:]\\s*")
/** Optional opener, an upper-case 2–4 letter code not followed by another letter, then the next non-space char. */
private val PREFIX = Regex("^([\\[(|]?)\\s*([A-Z]{2,4})(?![A-Za-z])\\s*(\\S?)")
private const val SEPARATORS = "|:-])"

private fun codeCountry(code: String): String? = ALIASES[code] ?: code.takeIf { it in COUNTRIES }

/** A language named in a category or channel: in English or as it calls itself. */
private val LANGUAGE_WORDS: Map<String, String> = buildMap {
    // Each one's own English name.
    "English Arabic Turkish French German Spanish Italian Portuguese Dutch Polish Hindi Urdu Persian Russian Greek Albanian Kurdish Chinese Japanese Korean Thai Swedish Norwegian Danish Finnish Icelandic Romanian Bulgarian Serbian Croatian Bosnian Slovenian Slovak Macedonian Czech Hungarian Hebrew Ukrainian Belarusian Lithuanian Latvian Estonian Armenian Georgian Azerbaijani Kazakh Uzbek Tamil Telugu Malayalam Kannada Marathi Gujarati Punjabi Bengali Pashto Sinhala Nepali Vietnamese Filipino Indonesian Malay Somali Amharic Swahili Afrikaans"
        .split(' ').forEach { put(it.uppercase(), it) }
    fun own(language: String, words: String) = words.split(' ').forEach { put(it, language) }
    own("French", "FRANÇAIS FRANCAIS FRANÇAISE FRANCAISE VOSTFR"); own("German", "DEUTSCH DEUTSCHE DEUTSCHER DEUTSCHES"); own("Spanish", "ESPAÑOL ESPANOL ESPAÑOLA ESPANOLA CASTELLANO LATINO LATIN TELEMUNDO UNIVISION UNIMAS")
    own("Italian", "ITALIANO ITALIANA ITALIANI ITALIANE"); own("Portuguese", "PORTUGUÊS PORTUGUES DUBLADO DUBLADOS LEGENDADO LEGENDADOS"); own("Dutch", "NEDERLANDS NEDERLANDSE VLAAMS VLAAMSE FLEMISH")
    own("Polish", "POLSKI POLSKIE"); own("Turkish", "TÜRK TURK TÜRKÇE TURKCE TURKSIH"); own("Russian", "RUSSAIN"); own("Persian", "FARSI"); own("Albanian", "SHQIP"); own("Swedish", "SVENSK SVENSKA"); own("Norwegian", "NORSK NORSKE")
    own("Danish", "DANSK DANSKE"); own("Finnish", "SUOMEN SUOMALAISET"); own("Icelandic", "ÍSLANDS ÍSLENSKT ÍSLENSKAR"); own("Romanian", "ROMÂNESC ROMANESC ROMÂNEȘTI ROMANESTI"); own("Serbian", "SRPSKI SRPSKE"); own("Croatian", "HRVATSKI HRVATSKE"); own("Hungarian", "MAGYAR")
    own("Czech", "ČESKY ČESKÉ CESKY CESKE"); own("Hindi", "BOLLYWOOD"); own("Telugu", "TELEGU TOLLYWOOD"); own("Tamil", "KOLLYWOOD"); own("Punjabi", "PANJABI"); own("Bengali", "BANGLA BANGAL BENGAL")
    own("Filipino", "TAGALOG PINOY"); own("Chinese", "MANDARIN CANTONESE"); own("Azerbaijani", "AZERI")
}

/** With one of these a language or country is where it's played, not what it's in: "FRENCH OPEN", "MUAY THAI". */
private val EVENTS = setOf("OPEN", "GP", "PRIX", "CUP", "LEAGUE", "CHAMPIONSHIP", "CHAMPIONSHIPS", "MASTERS", "OLYMPICS", "PPV", "MUAY", "BOXING")

private fun words(upper: String): List<String> = upper.split(NOT_LETTERS).filter { it.isNotEmpty() }
private val NOT_LETTERS = Regex("[^\\p{L}\\p{M}\\p{N}]+")

/** "TURKISH SERIES ARABIC DUBBED" is Arabic, "KOREAN DRAMA ENGLISH SUB" Korean. */
private fun languageWord(words: List<String>): String? {
    if (words.any { it in EVENTS }) return null
    val named = words.indices.filter { words[it] in LANGUAGE_WORDS }
    fun near(i: Int, start: String) = words.getOrNull(i + 1)?.startsWith(start) == true
    val at = named.firstOrNull { near(it, "DUB") || near(it, "AUDIO") } ?: named.firstOrNull { !near(it, "SUB") } ?: named.firstOrNull() ?: return null
    return LANGUAGE_WORDS.getValue(words[at])
}

/** A channel's or title's country: only a code in front, a region with a country ("EU| SCHWEIZ"), a language or an alphabet says it. Categories: [detectCategory]. */
fun detectCountry(name: String): String? = prefixed(name)?.first ?: regionCountry(name.trim()) ?: languageWord(words(name.uppercase()))?.let { "lang:$it" } ?: dominantScript(name)

/** The country of the code in front, and what follows it. */
private fun prefixed(name: String): Pair<String, String>? {
    var s = name.trim()
    val noise = NOISE.find(s)
    if (noise != null) s = s.substring(noise.range.last + 1)
    val m = PREFIX.find(s) ?: return null
    val (opener, code, next) = m.destructured
    val country = codeCountry(code) ?: return null
    // A bare "CODE " only counts after noise like "4K-", so "USA Network" stays null.
    if (opener.isEmpty() && !(next.isNotEmpty() && next[0] in SEPARATORS) && noise == null) return null
    return country to s.substring(m.groups[2]!!.range.last + 1).trimStart { !it.isLetterOrDigit() }
}

/** Codes that are also short for a topic: then they aren't a country's ("HR| HORSE RACING"). */
private val TOPICS: Map<String, List<String>> = mapOf("HR" to listOf("HORSE"), "CS" to listOf("CHRISTMAS"), "CL" to listOf("CHAMPIONS"), "CR" to listOf("CARIBBEAN"), "SP" to listOf("SPORT"), "SD" to listOf(""))

/** Says how good the picture is, not what's in the category. */
private val QUALITY = setOf("SD", "HD", "FHD", "QHD", "UHD", "4K", "8K", "RAW", "HEVC", "H265", "VIP", "GOLD", "PREMIUM", "TV", "60FPS", "50FPS", "3840P", "F", "DOLBY", "AUDIO", "VISION")

/** Codes that are no other word, so they count with nothing between them and the rest: "UK SPORTS". */
private val PLAIN_CODES = setOf("UK", "GB", "USA", "UAE", "KSA", "EXYU")
/** What follows any other code when it is one: "DE SPORT", not "DE NIRO". */
private val PLAIN_TOPICS = setOf("SPORT", "SPORTS", "MOVIE", "MOVIES", "FILM", "FILMS", "FILME", "CINEMA", "SERIES", "SERIE", "KIDS", "NEWS", "MUSIC", "DOCUMENTARY", "DOCUMENTARIES", "ENTERTAINMENT",
    "GENERAL", "REGIONAL", "LOCAL", "LOCALS", "CHANNELS", "VOD", "TV", "RADIO", "VIP", "HD", "FHD", "UHD", "4K")
private val PARTS = Regex("[|┃│▎▏•·★☆✪✦✧●◉»›>~:/\\[\\](){}–—]+|\\s-+\\s")

/** A category's country, language or region: as [detectCountry], and from flags, codes further on and countries' names too ("MOVIES [DE]", "FRANCE HD"). */
fun detectCategory(name: String): String? {
    flagCountry(name)?.let { return it }
    val s = if (name.all { it.code < 128 }) name.trim() else java.text.Normalizer.normalize(name, java.text.Normalizer.Form.NFKC).trim() // "𝐅𝐑", "ᴴᴰ"
    val code = PREFIX.find(s.replace(NOISE, ""))?.groupValues?.get(2)
    val upper = s.uppercase()
    prefixed(s)?.let { (country, rest) ->
        val after = words(rest.uppercase())
        val c = COUNTRIES[country] ?: return within(country, after)
        // "CH| CHINA", "SA| SOUTH AFRICA", "BH| BOSNIA VIP": the code is short for the name that follows, or the name is all there is.
        placeNamed(after, 0)?.let { (place, label) ->
            val n = label.split(' ')
            if (place != country && (COUNTRIES[place]?.language == c.language || label.startsWith(code!!) || n.joinToString("") { it.take(1) } == code || after.drop(n.size).all { it in QUALITY })) return place
        }
        if (TOPICS[code]?.any { t -> after.firstOrNull()?.startsWith(t) != false } == true) return detectCategory(rest)
        // "CA| KIDS FR"
        val last = words(rest).lastOrNull { it !in QUALITY }?.takeIf { it.length == 2 }?.let(::codeCountry)?.let { COUNTRIES[it]?.language }
        if (last != null && last in ALSO[country].orEmpty()) return "lang:$last"
        // Elsewhere a language says where the films are from: "PL| TURKISH SERIES" is for Poland. "EN" is a language already.
        languageWord(after)?.takeIf { it != c.language && (it in ALSO[country].orEmpty() || c.language == "English" && code != "EN") }?.let { return "lang:$it" }
        return country
    }
    val parts = s.split(PARTS).map { it.trim() }.filter { it.isNotEmpty() }
    parts.firstNotNullOfOrNull { if (it == "SD") null else codeCountry(it) }?.let { return it }
    val words = words(upper)
    val events = words.any { it in EVENTS }
    if ("MULTI" in words || "MULTISUB" in words) return null
    if (!events) placeNamed(words, 0)?.first?.takeIf { it.startsWith("region:") }?.let { return within(it, words) }
    val plain = words(s) // as written: a code is in capitals
    plain.firstOrNull()?.let { first -> codeCountry(first)?.takeIf { first in PLAIN_CODES || first != "SD" && first != "LA" && plain.getOrNull(1)?.uppercase() in PLAIN_TOPICS }?.let { return it } }
    plain.lastOrNull()?.takeIf { it in PLAIN_CODES }?.let { return codeCountry(it) }
    val language = languageWord(words)
    val place = if (events) null else words.indices.firstNotNullOfOrNull { placeNamed(words, it) }?.first
    if (place != null && (language == null || COUNTRIES[place]?.language == language)) return place
    return language?.let { "lang:$it" } ?: dominantScript(words.filter { it !in QUALITY }.joinToString(" "))
}

/** What of a region the words name: one of its languages or countries, else the region. */
private fun within(region: String, words: List<String>): String {
    val languages = REGIONS[region.removePrefix("region:")].orEmpty()
    languageWord(words)?.takeIf { it in languages || it == "English" }?.let { return "lang:$it" }
    return words.indices.firstNotNullOfOrNull { i -> placeNamed(words, i)?.first?.takeIf { COUNTRIES[it]?.language in languages } } ?: region
}

/** 🇫🇷 is the letters F and R of their own. */
private fun flagCountry(s: String): String? {
    val letters = s.codePoints().filter { it in 0x1F1E6..0x1F1FF }.limit(2).toArray()
    return if (letters.size < 2) null else letters.joinToString("") { ('A' + (it - 0x1F1E6)).toString() }.takeIf { it in COUNTRIES }
}

/** "EU| SCHWEIZ" (#123): a region code, then a country named in English or its own language. */
private val REGION = Regex("^[\\[(|]?\\s*(?:EU|EUR|EUROPE)\\s*[|:\\-\\])]\\s*(.+)")
private val COUNTRY_NAMES: Map<String, String> = COUNTRIES.entries.filter { it.key != "SA" }.associate { (code, c) -> c.label.uppercase() to code } + mapOf(
    "UK" to "GB", "ENGLAND" to "GB", "SCOTLAND" to "GB", "WALES" to "GB", "BRITISH" to "GB", "SCHWEIZ" to "CH", "SUISSE" to "CH", "SVIZZERA" to "CH", "SWISS" to "CH", "DEUTSCHLAND" to "DE", "ÖSTERREICH" to "AT",
    "OSTERREICH" to "AT", "BELGIQUE" to "BE", "BELGIË" to "BE", "BELGIE" to "BE", "ESPAÑA" to "ES", "ESPANA" to "ES", "ITALIA" to "IT",
    "NEDERLAND" to "NL", "HOLLAND" to "NL", "POLSKA" to "PL", "TÜRKIYE" to "TR", "TURKIYE" to "TR", "SVERIGE" to "SE", "NORGE" to "NO",
    "DANMARK" to "DK", "SUOMI" to "FI", "SHQIPERI" to "AL", "SHQIPËRI" to "AL", "SRBIJA" to "RS", "HRVATSKA" to "HR",
    "MAGYARORSZÁG" to "HU", "MAGYARORSZAG" to "HU", "ČESKO" to "CZ", "CESKO" to "CZ", "CZECH REPUBLIC" to "CZ", "ROMÂNIA" to "RO",
    "SAUDI ARABIA" to "SA", "KOREA" to "KR", "BRASIL" to "BR", "MÉXICO" to "MX", "INDIAN" to "IN", "PAKISTANI" to "PK", "IRISH" to "IE", "CANADIAN" to "CA", "BOSNIA" to "BA", "MACEDONIA" to "MK",
)
/** Only for categories: what a region is called there. */
private val PLACES: Map<String, String> = COUNTRY_NAMES + mapOf(
    "EX YU" to "region:Ex-Yugoslavia", "BALKAN" to "region:Ex-Yugoslavia", "BALKANS" to "region:Ex-Yugoslavia", "NORDIC" to "region:Nordic", "SCANDINAVIA" to "region:Nordic", "SCANDINAVIAN" to "region:Nordic",
    "LATIN AMERICA" to "region:Latin America", "AMERICA LATINA" to "region:Latin America", "AMÉRICA LATINA" to "region:Latin America", "LATAM" to "region:Latin America",
    "AFRICA" to "region:Africa", "AFRICAN" to "region:Africa", "ASIA" to "region:Asia", "ASIAN" to "region:Asia", "SURINAME" to "lang:Dutch", "DOMINICANA" to "DO", "QUÉBEC" to "lang:French", "QUEBEC" to "lang:French", "BULGARIYA" to "BG", "EMIRATES" to "AE", "SAUDI" to "SA", "IRAQI" to "IQ", "ALGERIE" to "DZ", "ALGÉRIE" to "DZ", "VENEZULA" to "VE", "ETHOPIA" to "ET",
)

/** The country or region whose name is at [at], the longest one, and that name. */
private fun placeNamed(words: List<String>, at: Int): Pair<String, String>? =
    (3 downTo 1).firstNotNullOfOrNull { n -> if (at + n > words.size) null else words.subList(at, at + n).joinToString(" ").let { name -> PLACES[name]?.let { it to name } } }

private fun regionCountry(s: String): String? {
    val rest = REGION.find(s)?.groupValues?.get(1)?.uppercase() ?: return null
    return COUNTRY_NAMES.entries.filter { (name) -> rest.startsWith(name) && rest.getOrNull(name.length)?.isLetter() != true }
        .maxByOrNull { it.key.length }?.value
}

/** Letters only one of an alphabet's languages has, the surest first. */
private val OWN_LETTERS: Map<String, List<Pair<String, String>>> = mapOf(
    "Arab" to listOf("ٹڈڑںے" to "Urdu", "ڕێۆڵ" to "Kurdish", "پچژگیک" to "Persian"),
    "Cyrl" to listOf("қғәңұ" to "Kazakh", "ў" to "Belarusian", "іїєґ" to "Ukrainian", "ѓќѕ" to "Macedonian", "ђћљњџј" to "Serbian"),
)

private fun dominantScript(s: String): String? {
    var letters = 0
    val counts = HashMap<String, Int>()
    s.codePoints().forEach { cp ->
        if (!Character.isLetter(cp)) return@forEach
        letters++
        SCRIPTS[Character.UnicodeScript.of(cp)]?.let { counts.merge(it.first, 1, Int::plus) }
    }
    if ("Jpan" in counts) counts.merge("Jpan", counts.remove("Hani") ?: 0, Int::plus) // Japanese has Chinese characters too
    val best = counts.maxByOrNull { it.value } ?: return null
    if (best.value * 2 < letters) return null
    val low = s.lowercase()
    return OWN_LETTERS[best.key]?.firstOrNull { (own) -> low.any { it in own } }?.let { "lang:${it.second}" } ?: "script:${best.key}"
}

/** The language a category is listed under; a region is listed as itself. */
fun languageOf(country: String?): String = when {
    country == null -> "Other"
    country.startsWith("region:") -> country.removePrefix("region:")
    country.startsWith("script:") -> SCRIPT_BY_TAG[country.removePrefix("script:")]?.third ?: "Other"
    country.startsWith("lang:") -> country.removePrefix("lang:")
    else -> COUNTRIES[country]?.language ?: "Other"
}

/** What is listed as one: a language given without a country, whatever gave it ("AR|", Arabic letters, "ARABIC"). */
fun countryKey(country: String?): String? = if (country == "SA" || country != null && (country.startsWith("lang:") || country.startsWith("script:"))) "lang:" + languageOf(country) else country

/** ISO codes of the countries whose language is [language] ("English" → GB, US, CA, AU, IE, NZ). */
fun countriesOfLanguage(language: String): Set<String> = COUNTRIES.filterValues { it.language == language && it.guides }.keys

fun countryLabel(country: String?): String = when {
    country == null -> "Other"
    country.startsWith("script:") -> SCRIPT_BY_TAG[country.removePrefix("script:")]?.let { "${it.second} script" } ?: country
    country.startsWith("region:") -> REGIONS[country.removePrefix("region:")]?.joinToString() ?: country
    country.startsWith("lang:") -> "Any country"
    else -> COUNTRIES[country]?.label ?: country
}

/** Every language something can be detected as. */
private val LANGUAGES: Set<String> = COUNTRIES.values.mapTo(HashSet()) { it.language } + ALSO.values.flatten() + LANGUAGE_WORDS.values + SCRIPTS.values.map { it.third }

/** The app's own language when one is picked, on Android before 13 (from 13 the default locale is that one already): an Albanian whose TV has no Albanian. */
@Volatile var appLocale: java.util.Locale? = null

/** The TV's language as an English name ("English", "Arabic"), the form [languageOf] returns; one nothing is ever detected as (Welsh) gives its country's. */
fun tvLanguage(locale: java.util.Locale = appLocale ?: java.util.Locale.getDefault()): String {
    val name = when (locale.language) {
        "nb", "nn", "no" -> "Norwegian" // Android's own name is "Norwegian Bokmål": a Norwegian TV hid everything Norwegian
        "tl", "fil" -> "Filipino"; "ckb" -> "Kurdish"; "yue" -> "Chinese"; "mo" -> "Romanian"
        else -> locale.getDisplayLanguage(java.util.Locale.ENGLISH)
    }
    return if (name in LANGUAGES) name else COUNTRIES[locale.country]?.language ?: name
}

/** The TV's country (ISO code, as [detectCountry]): its own setting's, else the first country of its language; null when neither is known. */
fun tvCountry(): String? = android.content.res.Resources.getSystem().configuration.locales[0].let { l ->
    l.country.ifEmpty { null } ?: countriesOfLanguage(l.getDisplayLanguage(java.util.Locale.ENGLISH)).firstOrNull()
}

/** Kept by "Match TV language": that language among its country's or region's, or none detected at all (generic names like "NETFLIX SERIES"). A [language] nothing is detected as hides nothing. */
fun matchesLanguage(country: String?, language: String): Boolean = languageOf(country).let { it == language || it == "Other" } || language !in LANGUAGES ||
    language in (if (country!!.startsWith("region:")) REGIONS[country.removePrefix("region:")] else ALSO[country]).orEmpty()
