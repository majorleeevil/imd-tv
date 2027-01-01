//! The sports, competitions and their homes: 1.5's list (Espn.kt).
use Region::*;
use Sport::*;

macro_rules! sports {
    ($($v:ident $key:literal $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Sport { $($v),+ }
        impl Sport {
            pub const ALL: &'static [Sport] = &[$($v),+];
            /// As settings keep it.
            pub fn key(self) -> &'static str { match self { $($v => $key),+ } }
            pub fn name(self) -> &'static str { match self { $($v => $name),+ } }
        }
    };
}
sports! { Football "soccer" "Football", AmericanFootball "football" "American Football", Basketball "basketball" "Basketball", Hockey "hockey" "Ice Hockey", Baseball "baseball" "Baseball", Rugby "rugby" "Rugby Union",
    RugbyLeague "rugby-league" "Rugby League", AussieRules "australian-football" "Australian Rules", Cricket "cricket" "Cricket", F1 "racing" "Formula 1", Golf "golf" "Golf", Tennis "tennis" "Tennis", Mma "mma" "UFC (MMA)",
    Nascar "nascar" "NASCAR", Motorsport "motorsport" "Motorsport", Boxing "boxing" "Boxing", Darts "darts" "Darts", Handball "handball" "Handball", Gaelic "gaelic" "Gaelic Games", Wrestling "wrestling" "Wrestling",
    Snooker "snooker" "Snooker", Lacrosse "lacrosse" "Lacrosse" }
impl Sport {
    pub fn parse(key: &str) -> Option<Self> { Self::ALL.iter().copied().find(|s| s.key() == key) }
    /// Its part of ESPN's addresses.
    pub fn path(self) -> &'static str { if self == Nascar { "racing" } else { self.key() } }
    /// The sports that start with a kick-off; the others just start.
    pub fn kicks_off(self) -> bool { matches!(self, Football | AmericanFootball | Rugby | RugbyLeague) }
}

macro_rules! regions {
    ($($v:ident $name:literal),+ $(,)?) => {
        /// Groups the competitions on their page.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Region { $($v),+ }
        impl Region { pub fn name(self) -> &'static str { match self { $(Region::$v => $name),+ } } }
    };
}
regions! { None "", England "England", Scotland "Scotland", Ireland "Ireland", Spain "Spain", Germany "Germany", Italy "Italy", France "France", Netherlands "Netherlands", Portugal "Portugal", Belgium "Belgium", Turkey "Türkiye",
    Greece "Greece", Austria "Austria", Denmark "Denmark", Norway "Norway", Sweden "Sweden", Usa "United States", Mexico "Mexico", Brazil "Brazil", Argentina "Argentina", Australia "Australia", Japan "Japan", China "China",
    India "India", SouthAfrica "South Africa", SaudiArabia "Saudi Arabia", Europe "Europe", Asia "Asia", International "International" }
impl Region {
    /// Its games can start after midnight in Europe.
    pub fn late(self) -> bool { matches!(self, Region::None | Usa | Mexico | Brazil | Argentina | Australia | Japan | China | India | Asia | International) }
}

#[derive(Debug)]
pub struct League {
    pub sport: Sport,
    /// ESPN's path, "eng.1", or TheSportsDB's id.
    pub slug: &'static str,
    pub name: &'static str,
    pub region: Region,
    pub cup: bool,
    /// ESPN has standings for it.
    pub table: bool,
    /// Its games are only asked for once it is followed: every league is a request each time.
    pub opt_in: bool,
    /// From TheSportsDB; programmes name it by one of these.
    pub words: &'static [&'static str],
    /// Added to its day's address.
    pub query: &'static str,
}
impl PartialEq for League { fn eq(&self, o: &League) -> bool { self.sport == o.sport && self.slug == o.slug } }
impl League {
    /// As settings keep it: "soccer/eng.1".
    pub fn id(&self) -> String { format!("{}/{}", self.sport.key(), self.slug) }
    pub fn sdb(&self) -> bool { !self.words.is_empty() }
    /// Golfers, fighters, players and drivers aren't teams, and TheSportsDB's lists aren't read.
    pub fn has_teams(&self) -> bool { !matches!(self.sport, Golf | Tennis | Mma | Nascar) && !self.sdb() }

    const fn cup(self) -> Self { Self { cup: true, table: false, ..self } }
    const fn cup_table(self) -> Self { Self { cup: true, ..self } }
    const fn no_table(self) -> Self { Self { table: false, ..self } }
    const fn extra(self) -> Self { Self { opt_in: true, ..self } }
    const fn query(self, query: &'static str) -> Self { Self { query, ..self } }
}
const fn of(sport: Sport, slug: &'static str, name: &'static str, region: Region) -> League { League { sport, slug, name, region, cup: false, table: true, opt_in: false, words: &[], query: "" } }
const fn sdb(sport: Sport, slug: &'static str, name: &'static str, words: &'static [&'static str]) -> League { League { words, ..of(sport, slug, name, Region::None).no_table() } }

/// ESPN's college basketball day is only the best 25 teams' games unless asked for all of Division I.
const ALL_COLLEGES: &str = "&groups=50&limit=300";

pub static LEAGUES: &[League] = &[
    of(Football, "eng.1", "Premier League", England), of(Football, "eng.2", "Championship", England), of(Football, "eng.fa", "FA Cup", England).cup(),
    of(Football, "eng.league_cup", "League Cup", England).cup(), of(Football, "eng.trophy", "EFL Trophy", England).cup(), of(Football, "eng.charity", "Community Shield", England).cup(),
    of(Football, "sco.1", "Scottish Premiership", Scotland), of(Football, "sco.tennents", "Scottish Cup", Scotland).cup(), of(Football, "sco.cis", "Scottish League Cup", Scotland).cup(),
    of(Football, "esp.1", "LaLiga", Spain), of(Football, "esp.copa_del_rey", "Copa del Rey", Spain).cup(), of(Football, "esp.super_cup", "Supercopa", Spain).cup(),
    of(Football, "ger.1", "Bundesliga", Germany), of(Football, "ger.dfb_pokal", "DFB-Pokal", Germany).cup(), of(Football, "ger.super_cup", "Supercup", Germany).cup(),
    of(Football, "ita.1", "Serie A", Italy), of(Football, "ita.coppa_italia", "Coppa Italia", Italy).cup(), of(Football, "ita.super_cup", "Supercoppa", Italy).cup(),
    of(Football, "fra.1", "Ligue 1", France), of(Football, "fra.coupe_de_france", "Coupe de France", France).cup(), of(Football, "fra.super_cup", "Trophée des Champions", France).cup(),
    of(Football, "uefa.champions", "Champions League", Europe).cup_table(), of(Football, "uefa.europa", "Europa League", Europe).cup_table(),
    of(Football, "uefa.europa.conf", "Conference League", Europe).cup_table(), of(Football, "eng.3", "League One", England).extra(), of(Football, "eng.4", "League Two", England).extra(),
    of(Football, "eng.5", "National League", England).extra(), of(Football, "irl.1", "League of Ireland Premier Division", Ireland).extra(),
    of(Football, "ksa.1", "Saudi Pro League", SaudiArabia).extra(), of(Football, "ksa.kings.cup", "King's Cup", SaudiArabia).cup().extra(),
    of(Football, "afc.champions", "AFC Champions League Elite", Asia).cup_table().extra(), of(Football, "fifa.world", "World Cup", International).cup_table().extra(),
    of(Football, "fifa.worldq.uefa", "World Cup Qualifying (Europe)", International).cup_table().extra(), of(Football, "uefa.euro", "European Championship", International).cup_table().extra(),
    of(Football, "uefa.euroq", "Euro Qualifying", International).cup_table().extra(), of(Football, "uefa.nations", "Nations League", International).cup_table().extra(),
    of(Football, "fifa.friendly", "International Friendlies", International).cup().extra(), of(Football, "concacaf.gold", "Gold Cup", International).cup_table().extra(),
    of(Football, "concacaf.nations.league", "CONCACAF Nations League", International).cup_table().extra(), of(Football, "conmebol.america", "Copa América", International).cup_table().extra(),
    of(Football, "afc.asian.cup", "AFC Asian Cup", International).cup_table().extra(), of(Football, "caf.nations", "Africa Cup of Nations", International).cup_table().extra(),
    of(Football, "eng.w.1", "Women's Super League", England).extra(), of(Football, "esp.2", "LaLiga 2", Spain).extra(), of(Football, "ger.2", "2. Bundesliga", Germany).extra(),
    of(Football, "ita.2", "Serie B", Italy).extra(), of(Football, "fra.2", "Ligue 2", France).extra(), of(Football, "ned.1", "Eredivisie", Netherlands).extra(),
    of(Football, "por.1", "Primeira Liga", Portugal).extra(), of(Football, "por.taca.portugal", "Taça de Portugal", Portugal).cup().extra(), of(Football, "bel.1", "Belgian Pro League", Belgium).extra(),
    of(Football, "tur.1", "Süper Lig", Turkey).extra(), of(Football, "gre.1", "Greek Super League", Greece).extra(), of(Football, "aut.1", "Austrian Bundesliga", Austria).extra(),
    of(Football, "den.1", "Danish Superliga", Denmark).extra(), of(Football, "nor.1", "Eliteserien", Norway).extra(), of(Football, "swe.1", "Allsvenskan", Sweden).extra(),
    of(Football, "usa.1", "MLS", Usa).extra(), of(Football, "usa.nwsl", "NWSL", Usa).extra(), of(Football, "mex.1", "Liga MX", Mexico).extra(), of(Football, "bra.1", "Brasileirão", Brazil).extra(),
    of(Football, "bra.2", "Brasileirão Série B", Brazil).extra(), of(Football, "bra.copa_do_brazil", "Copa do Brasil", Brazil).cup().extra(),
    of(Football, "arg.1", "Argentine Liga Profesional", Argentina).extra(), of(Football, "aus.1", "A-League Men", Australia).extra(), of(Football, "jpn.1", "J.League", Japan).extra(),
    of(Football, "chn.1", "Chinese Super League", China).extra(), of(Football, "ind.1", "Indian Super League", India).extra(), of(Football, "rsa.1", "South African Premiership", SouthAfrica).extra(),
    of(Football, "uefa.wchampions", "Women's Champions League", Europe).cup_table().extra(), of(Football, "uefa.super_cup", "UEFA Super Cup", Europe).cup().extra(),
    of(Football, "conmebol.libertadores", "Copa Libertadores", International).cup_table().extra(), of(Football, "conmebol.sudamericana", "Copa Sudamericana", International).cup_table().extra(),
    of(Football, "concacaf.champions", "CONCACAF Champions Cup", International).cup().extra(), of(Football, "caf.champions", "CAF Champions League", International).cup_table().extra(),
    of(AmericanFootball, "nfl", "NFL", Region::None), of(Basketball, "nba", "NBA", Region::None), of(Hockey, "nhl", "NHL", Region::None), of(Baseball, "mlb", "MLB", Region::None),
    of(Rugby, "267979", "Premiership Rugby", England), of(Rugby, "270559", "Top 14", France), of(Rugby, "270557", "United Rugby Championship", Europe),
    of(Rugby, "271937", "Champions Cup", Europe).cup(), of(Rugby, "272073", "Challenge Cup", Europe).cup(), of(Rugby, "180659", "Six Nations", International).cup_table(),
    of(Rugby, "244293", "The Rugby Championship", International).cup_table(), of(Rugby, "164205", "Rugby World Cup", International).cup_table(), of(RugbyLeague, "3", "NRL", Region::None),
    of(AussieRules, "afl", "AFL", Region::None), sdb(RugbyLeague, "4415", "Super League", &["super league", "rugby league"]), of(F1, "f1", "Formula 1", Region::None),
    of(AmericanFootball, "college-football", "College Football", Region::None).no_table().extra().query("&groups=90&limit=400"),
    of(Basketball, "mens-college-basketball", "Men's College Basketball", Region::None).no_table().extra().query(ALL_COLLEGES), of(Basketball, "fiba", "FIBA World Cup", International).cup().extra(),
    of(Basketball, "womens-college-basketball", "Women's College Basketball", Region::None).no_table().extra().query(ALL_COLLEGES),
    of(Hockey, "mens-college-hockey", "Men's College Hockey", Region::None).no_table().extra(), of(Hockey, "womens-college-hockey", "Women's College Hockey", Region::None).no_table().extra(),
    of(Baseball, "college-baseball", "College Baseball", Region::None).no_table().extra(), of(Football, "usa.ncaa.m.1", "NCAA Men's Soccer", Usa).no_table().extra(),
    of(Football, "usa.ncaa.w.1", "NCAA Women's Soccer", Usa).no_table().extra(), of(Lacrosse, "mens-college-lacrosse", "Men's College Lacrosse", Region::None).no_table().extra(),
    of(Lacrosse, "womens-college-lacrosse", "Women's College Lacrosse", Region::None).no_table().extra(), of(Golf, "pga", "PGA Tour", Region::None).no_table(),
    of(Golf, "eur", "DP World Tour", Region::None).no_table(), of(Golf, "lpga", "LPGA Tour", Region::None).no_table(), of(Tennis, "atp", "ATP", Region::None).no_table(),
    of(Tennis, "wta", "WTA", Region::None).no_table(), of(Mma, "ufc", "UFC", Region::None).no_table(), of(Mma, "pfl", "PFL", Region::None).no_table(),
    of(Nascar, "nascar-premier", "NASCAR Cup Series", Region::None).no_table(), of(Nascar, "nascar-secondary", "NASCAR O'Reilly Auto Parts Series", Region::None).no_table(),
    of(Nascar, "nascar-truck", "NASCAR Truck Series", Region::None).no_table(), sdb(Motorsport, "4407", "MotoGP", &["motogp", "moto gp"]), sdb(Motorsport, "4371", "Formula E", &["formula e"]),
    sdb(Motorsport, "4489", "Supercars", &["supercars"]), sdb(Boxing, "4445", "Boxing", &["boxing"]), sdb(Wrestling, "4444", "WWE", &["wwe", "raw", "smackdown"]),
    sdb(Darts, "4554", "PDC Darts", &["darts"]), sdb(Snooker, "4555", "World Snooker", &["snooker"]), sdb(Handball, "4533", "Handball-Bundesliga", &["handball"]),
    sdb(Handball, "4536", "French LNH Division 1", &["handball"]), sdb(Handball, "4980", "EHF Champions League", &["handball"]), sdb(Handball, "5275", "EHF European League", &["handball"]),
    sdb(Gaelic, "5564", "All-Ireland Senior Football Championship", &["gaa"]), sdb(Gaelic, "5565", "All-Ireland Senior Hurling Championship", &["gaa"]),
    sdb(Gaelic, "5566", "Connacht Senior Football Championship", &["gaa"]), sdb(Gaelic, "5567", "Leinster Senior Football Championship", &["gaa"]),
    sdb(Gaelic, "5568", "Munster Senior Football Championship", &["gaa"]), sdb(Gaelic, "5569", "Ulster Senior Football Championship", &["gaa"]),
    sdb(Gaelic, "5570", "Munster Senior Hurling Championship", &["gaa"]), sdb(Gaelic, "5571", "Leinster Senior Hurling Championship", &["gaa"]), of(Cricket, "header", "Cricket", Region::None),
];
pub fn league(id: &str) -> Option<&'static League> { LEAGUES.iter().find(|l| l.id() == id) }
