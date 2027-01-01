//! Streaming XMLTV reader: memory use does not grow with the file. It reads as the TV app's parser does in relaxed mode:
//! a bare & and HTML entities stay as text, and a file cut short is an error after what came before was handed over.
use crate::names::display_name::trim;
use crate::names::normaliser::collapse_spaces;
use crate::{Error, Result};
use quick_xml::encoding::DecodingReader;
use quick_xml::events::{BytesStart, Event};
use regex::Regex;
use std::io::{BufRead, Chain, Cursor, Read};
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq)]
pub struct XChannel { pub id: String, pub display_names: Vec<String>, pub icon: Option<String> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct XProgramme {
    pub channel_id: String,
    /// Epoch ms.
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub desc: Option<String>,
    pub episode_num: Option<String>,
    pub icon: Option<String>,
    pub age_rating: Option<i64>,
    pub categories: Vec<String>,
}

/// `yyyyMMddHHmm[ss][ ±HHMM]` → epoch ms; a missing offset means UTC.
pub fn xmltv_time(s: &str) -> Option<i64> {
    static FORMAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*([0-9]{4})([0-9]{2})([0-9]{2})([0-9]{2})([0-9]{2})([0-9]{2})?\s*(?:([+-])([0-9]{2}):?([0-9]{2}))?").unwrap());
    let g = FORMAT.captures(s)?;
    let n = |i: usize| g.get(i).map_or(0, |m| m.as_str().parse::<u32>().unwrap_or(0));
    let local = chrono::NaiveDate::from_ymd_opt(n(1) as i32, n(2), n(3))?.and_hms_opt(n(4), n(5), n(6))?.and_utc().timestamp();
    let offset = i64::from(n(8) * 3600 + n(9) * 60);
    if n(9) > 59 || offset > 18 * 3600 { return None; }
    Some((if g.get(7).is_some_and(|m| m.as_str() == "-") { local + offset } else { local - offset }) * 1000)
}

/// UTF-8 with a wrong byte replaced instead of ending the guide, as Java reads it.
struct Lossy<R> { inner: R, tail: Vec<u8>, out: Vec<u8>, at: usize }

impl<R: BufRead> Lossy<R> {
    fn fill(&mut self) -> std::io::Result<()> {
        while self.at == self.out.len() {
            self.out.clear();
            self.at = 0;
            let chunk = self.inner.fill_buf()?;
            let n = chunk.len();
            self.tail.extend_from_slice(chunk);
            self.inner.consume(n);
            if self.tail.is_empty() { break; }
            let mut used = 0;
            for c in self.tail.utf8_chunks() {
                self.out.extend_from_slice(c.valid().as_bytes());
                used += c.valid().len();
                let bad = c.invalid();
                if bad.is_empty() { continue; }
                // A character cut by the end of a chunk waits for the rest.
                if n > 0 && used + bad.len() == self.tail.len() && std::str::from_utf8(bad).is_err_and(|e| e.error_len().is_none()) { break; }
                self.out.extend_from_slice("\u{fffd}".as_bytes());
                used += bad.len();
            }
            self.tail.drain(..used);
        }
        Ok(())
    }
}

type Rest<R> = Chain<Cursor<Vec<u8>>, R>;
enum Input<R: BufRead> { Utf8(Lossy<Rest<R>>), Other(DecodingReader<Rest<R>>) }

impl<R: BufRead> Read for Input<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.fill_buf()?.read(buf)?;
        self.consume(n);
        Ok(n)
    }
}
impl<R: BufRead> BufRead for Input<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        match self {
            Self::Utf8(l) => { l.fill()?; Ok(&l.out[l.at..]) }
            Self::Other(d) => d.fill_buf(),
        }
    }
    fn consume(&mut self, n: usize) {
        match self {
            Self::Utf8(l) => l.at += n,
            Self::Other(d) => d.consume(n),
        }
    }
}

fn damaged() -> Error { Error::data("The guide file is damaged or was cut short") }

/// Looks at the start of the file for the encoding it names, then gives the whole of it back.
fn open<R: BufRead>(mut input: R) -> Result<Input<R>> {
    static NAMED: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r#"^(?:\xEF\xBB\xBF)?<\?xml[^>]*?encoding\s*=\s*["']([^"']*)"#).unwrap());
    let mut head = Vec::new();
    (&mut input).take(1024).read_until(b'>', &mut head)?;
    let utf16 = head.starts_with(&[0xff, 0xfe]) || head.starts_with(&[0xfe, 0xff]) || head.starts_with(&[b'<', 0]) || head.starts_with(&[0, b'<']);
    let utf8 = !utf16 && NAMED.captures(&head).is_none_or(|c| c[1].eq_ignore_ascii_case(b"utf-8") || c[1].eq_ignore_ascii_case(b"utf8"));
    let all = Cursor::new(head).chain(input);
    Ok(if utf8 { Input::Utf8(Lossy { inner: all, tail: Vec::new(), out: Vec::new(), at: 0 }) } else { Input::Other(DecodingReader::new(all)) })
}

enum Token { Start(BytesStart<'static>), End, Text(String), Eof }

struct Xml<R: BufRead> {
    reader: quick_xml::Reader<Input<R>>,
    buf: Vec<u8>,
    /// The file names an outside DTD: the TV's parser then drops entities it doesn't know.
    outside_dtd: bool,
}

/// What `&name;` stands for.
fn entity(name: &str, outside_dtd: bool) -> Result<String> {
    Ok(match name {
        "amp" => "&".into(),
        "lt" => "<".into(),
        "gt" => ">".into(),
        "quot" => "\"".into(),
        "apos" => "'".into(),
        _ => {
            // Not a name at all ("& Jerry;"): it was only an ampersand.
            if !name.chars().all(|c| !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '#')) { return Ok(format!("&{name};")); }
            if let Some(n) = name.strip_prefix('#') {
                let code = match n.strip_prefix('x') { Some(h) => u32::from_str_radix(h, 16), None => n.parse() };
                code.ok().and_then(char::from_u32).ok_or_else(damaged)?.into()
            } else if outside_dtd { String::new() } else { format!("&{name};") }
        }
    })
}

/// An attribute's value: line breaks in it are spaces, its entities are read, and a & that starts none stays.
fn unescape(raw: &str, outside_dtd: bool) -> Result<String> {
    let raw = raw.replace("\r\n", " ").replace(['\r', '\n'], " ");
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw.as_str();
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let end = rest.find(|c: char| c.is_ascii() && !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '#'))).unwrap_or(rest.len());
        if rest[end..].starts_with(';') {
            out.push_str(&entity(&rest[..end], outside_dtd)?);
            rest = &rest[end + 1..];
        } else {
            out.push('&');
        }
    }
    Ok(out + rest)
}

impl<R: BufRead> Xml<R> {
    fn next(&mut self) -> Result<Token> {
        loop {
            self.buf.clear();
            let event = self.reader.read_event_into(&mut self.buf).map_err(|e| match e {
                quick_xml::Error::Io(e) => std::io::Error::from(e.kind()).into(),
                _ => damaged(),
            })?;
            return Ok(match event {
                Event::Start(e) => Token::Start(e.into_owned()),
                Event::End(_) => Token::End,
                Event::Text(t) => Token::Text(t.xml10_content().into_owned()),
                Event::CData(t) => Token::Text(t.xml10_content().into_owned()),
                Event::GeneralRef(r) => Token::Text(entity(&r, self.outside_dtd)?),
                Event::Eof => Token::Eof,
                Event::DocType(d) => { self.outside_dtd = d.contains("SYSTEM") || d.contains("PUBLIC"); continue; }
                Event::Decl(d) => {
                    let named = d.encoding().is_some();
                    match (d.encoder(), self.reader.get_mut()) {
                        (Some(enc), Input::Other(r)) => r.set_encoding(enc),
                        (None, Input::Other(_)) if named => return Err(Error::data("The guide file is in an encoding this app can't read")),
                        _ => {}
                    }
                    continue;
                }
                _ => continue,
            });
        }
    }

    fn attr(&self, e: &BytesStart, name: &str) -> Result<Option<String>> {
        // Given twice, the last one counts.
        match e.html_attributes().with_checks(false).flatten().filter(|a| a.key.as_ref() == name).last() {
            Some(a) => unescape(&a.value, self.outside_dtd).map(Some),
            None => Ok(None),
        }
    }

    /// Calls `child` for each direct child; it must read that child to its end.
    fn children(&mut self, mut child: impl FnMut(&mut Self, BytesStart<'static>) -> Result<()>) -> Result<()> {
        loop {
            match self.next()? {
                Token::Start(e) => child(self, e)?,
                Token::End => return Ok(()),
                Token::Eof => return Err(damaged()),
                Token::Text(_) => {}
            }
        }
    }

    /// The text of the element just opened; an element inside it is an error.
    fn text(&mut self) -> Result<String> {
        let mut out = String::new();
        loop {
            match self.next()? {
                Token::Text(t) => out.push_str(&t),
                Token::End => return Ok(out),
                _ => return Err(damaged()),
            }
        }
    }

    /// The trimmed text, if there is any.
    fn some_text(&mut self) -> Result<Option<String>> {
        let t = self.text()?;
        Ok(Some(trim(&t).to_string()).filter(|t| !t.is_empty()))
    }

    fn skip(&mut self) -> Result<()> {
        let mut depth = 1;
        while depth > 0 {
            match self.next()? {
                Token::Start(_) => depth += 1,
                Token::End => depth -= 1,
                Token::Eof => return Err(damaged()),
                Token::Text(_) => {}
            }
        }
        Ok(())
    }

    fn channel(&mut self, e: BytesStart) -> Result<Option<XChannel>> {
        let id = self.attr(&e, "id")?.map(|s| trim(&s).to_string()).filter(|s| !s.is_empty());
        let mut names = Vec::new();
        let mut icon = None;
        self.children(|x, c| {
            match c.name().as_ref() {
                "display-name" => names.extend(x.some_text()?),
                "icon" => { if icon.is_none() { icon = x.attr(&c, "src")?; } x.skip()?; }
                _ => x.skip()?,
            }
            Ok(())
        })?;
        Ok(id.map(|id| XChannel { id, display_names: names, icon }))
    }

    /// None: no usable times or channel.
    fn programme(&mut self, e: BytesStart) -> Result<Option<XProgramme>> {
        let start = self.attr(&e, "start")?.and_then(|s| xmltv_time(&s));
        let stop = self.attr(&e, "stop")?.and_then(|s| xmltv_time(&s));
        let channel = self.attr(&e, "channel")?.map(|s| trim(&s).to_string()).filter(|s| !s.is_empty());
        let mut p = XProgramme::default();
        let (mut title, mut sub_title, mut onscreen) = (None, None, None);
        self.children(|x, c| {
            match c.name().as_ref() {
                "rating" => x.children(|x, v| {
                    if v.name().as_ref() != "value" { return x.skip(); }
                    let age = crate::parental::age_of(Some(&x.text()?));
                    p.age_rating = p.age_rating.or(age);
                    Ok(())
                })?,
                "category" => p.categories.extend(x.some_text()?),
                // A line break in a title hides the rest in a one-line cell.
                "title" => { let t = collapse_spaces(&x.text()?); title.get_or_insert(t); }
                "desc" => { let t = x.some_text()?; p.desc = p.desc.take().or(t); }
                "sub-title" => { let t = x.some_text()?; sub_title = sub_title.take().or(t); }
                "episode-num" => {
                    let system = x.attr(&c, "system")?;
                    let t = x.some_text()?;
                    let slot = if system.as_deref() == Some("onscreen") { &mut onscreen } else { &mut p.episode_num };
                    *slot = slot.take().or(t);
                }
                "icon" => { if p.icon.is_none() { p.icon = x.attr(&c, "src")?; } x.skip()?; }
                _ => x.skip()?,
            }
            Ok(())
        })?;
        let (Some(start), Some(stop), Some(channel)) = (start, stop, channel) else { return Ok(None) };
        // No desc: the sub-title stands in (some guides name a game's teams only there).
        p.desc = p.desc.take().or(sub_title);
        p.episode_num = onscreen.or(p.episode_num.take());
        Ok(Some(XProgramme { channel_id: channel, start, stop, title: title.unwrap_or_default(), ..p }))
    }
}

/// Reads a guide, handing over channels and programmes as they come. Gives the number of programmes skipped as malformed.
pub fn parse(input: impl BufRead, mut on_channel: impl FnMut(XChannel), mut on_programme: impl FnMut(XProgramme)) -> Result<usize> {
    let mut reader = quick_xml::Reader::from_reader(open(input)?);
    let c = reader.config_mut();
    c.allow_dangling_amp = true;
    c.allow_unmatched_ends = true;
    c.check_end_names = false;
    c.expand_empty_elements = true;
    let mut x = Xml { reader, buf: Vec::new(), outside_dtd: false };
    let (mut skipped, mut depth, mut root_ended) = (0, 0usize, false);
    loop {
        match x.next()? {
            Token::Start(e) => match e.name().as_ref() {
                "channel" => { if let Some(ch) = x.channel(e)? { on_channel(ch); } }
                "programme" => match x.programme(e)? {
                    Some(p) => on_programme(p),
                    None => skipped += 1,
                },
                _ => depth += 1,
            },
            Token::End => {
                root_ended |= depth == 1;
                depth = depth.saturating_sub(1);
            }
            Token::Text(_) => {}
            Token::Eof => break,
        }
    }
    // A file can end anywhere between elements: without the root's end tag the download was cut short.
    if root_ended { Ok(skipped) } else { Err(damaged()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(s: &str) -> i64 { chrono::DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis() }
    fn read(xml: &[u8]) -> (crate::Result<usize>, Vec<XChannel>, Vec<XProgramme>) {
        let (mut c, mut p) = (Vec::new(), Vec::new());
        let r = parse(xml, |x| c.push(x), |x| p.push(x));
        (r, c, p)
    }
    fn programmes(xml: &str) -> Vec<XProgramme> { let r = read(xml.as_bytes()); r.0.unwrap(); r.2 }
    fn one(inner: &str) -> XProgramme { programmes(&format!(r#"<tv><programme start="20261108180000 +0000" stop="20261108183000 +0000" channel="a">{inner}</programme></tv>"#)).remove(0) }

    #[test] fn parses_channels_and_programmes() {
        let (r, c, p) = read(include_bytes!("../../tests/data/xmltv/guide.xml"));
        assert_eq!(r.unwrap(), 0);
        let ch = |id: &str, names: &[&str], icon: Option<&str>| XChannel { id: id.into(), display_names: names.iter().map(|s| s.to_string()).collect(), icon: icon.map(Into::into) };
        assert_eq!(c, [ch("bbc1.uk", &["BBC One", "BBC One HD"], Some("http://i/bbc1.png")), ch("itv1.uk", &["ITV 1"], None)]);
        assert_eq!(p.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["News at Six", "Regional News", "Quiz"]);
        assert_eq!((p[0].channel_id.as_str(), p[0].start, p[0].stop), ("bbc1.uk", ms("2026-11-08T18:00:00Z"), ms("2026-11-08T18:30:00Z")));
        assert_eq!(p[0].desc.as_deref(), Some("The latest & greatest news."));
        assert_eq!((p[0].episode_num.as_deref(), p[0].icon.as_deref()), (Some("S1E5"), Some("http://i/news.png")));
        assert_eq!(p[1].desc, None);
        assert_eq!((p[2].start, p[2].desc.as_deref()), (ms("2026-11-08T18:00:00Z"), Some("Questions.")));
    }
    #[test] fn rating_becomes_an_age_and_categories_are_kept() {
        let p = one(r#"<title>Film</title><category> Movie </category><category/><category>Drama</category><rating system="BBFC"><value>15</value><icon src="x"/></rating>"#);
        assert_eq!((p.age_rating, p.categories, p.icon), (Some(15), vec!["Movie".to_string(), "Drama".to_string()], None));
        assert_eq!(one("<title>News</title>").age_rating, None);
    }
    #[test] fn sub_title_stands_in_for_a_missing_desc() {
        assert_eq!(one("<sub-title>Galatasaray v Aston Villa</sub-title>").desc.as_deref(), Some("Galatasaray v Aston Villa"));
        assert_eq!(one("<sub-title>Round 1</sub-title><desc>Questions.</desc>").desc.as_deref(), Some("Questions."));
    }
    #[test] fn time_offsets() {
        for (s, iso) in [("20261025013000 +0100", "2026-10-25T00:30:00Z"), ("20261025013000 +0000", "2026-10-25T01:30:00Z"), ("20261025013000", "2026-10-25T01:30:00Z"),
            ("20261025013000 -0430", "2026-10-25T06:00:00Z"), ("202610250130 +01:00", "2026-10-25T00:30:00Z")] {
            assert_eq!(xmltv_time(s), Some(ms(iso)), "{s}");
        }
        for s in ["garbage", "20261345013000", "20261326010000 +0000", "20261025013000 +1900", "20261025013000 +0061"] { assert_eq!(xmltv_time(s), None, "{s}") }
    }
    #[test] fn tolerates_bare_ampersand_and_html_entities() {
        let (r, c, p) = read(br#"<tv>
  <channel id="a&amp;b"><display-name>M&S TV</display-name></channel>
  <programme start="20261108180000 +0000" stop="20261108183000 +0000" channel="a"><title>Tom & Jerry</title><desc>Cat&nbsp;and mouse; &#233;&#x41; <![CDATA[<b>&amp;]]> <!-- no --> &lt;3 &x; end &</desc></programme>
</tv>"#);
        assert_eq!(r.unwrap(), 0);
        assert_eq!((c[0].id.as_str(), c[0].display_names[0].as_str()), ("a&b", "M&S TV"));
        assert_eq!(p[0].title, "Tom & Jerry");
        assert_eq!(p[0].desc.as_deref(), Some("Cat&nbsp;and mouse; éA <b>&amp;  <3 &x; end &"));
    }
    #[test] fn an_outside_dtd_drops_unknown_entities_and_attributes_read_as_on_the_tv() {
        let p = programmes(concat!(r#"<!DOCTYPE tv SYSTEM "xmltv.dtd"><tv><programme start="20261108180000 +0000" stop="20261108183000 +0000" channel="a"><title>Cat&nbsp;mouse</title>"#,
            "<icon src='x' src='a&amp;b\nc'/></programme></tv>"));
        assert_eq!((p[0].title.as_str(), p[0].icon.as_deref()), ("Catmouse", Some("a&b c")));
        assert!(read(br#"<?xml version="1.0" encoding="nope"?><tv></tv>"#).0.is_err());
    }
    #[test] fn truncated_is_an_error_after_what_came_before() {
        let whole = r#"<tv><programme start="20261108180000 +0000" stop="20261108183000 +0000" channel="a"><title>T</title></programme><programme start="20261108180000 +0000" stop="20261108183000 +0000" channel="a"><title>U</title></programme></tv>"#;
        for cut in [whole.len() - 5, whole.len() - 30, whole.find("<title>U").unwrap() + 8] {
            let (r, _, p) = read(&whole.as_bytes()[..cut]);
            assert!(r.is_err(), "{cut}");
            assert_eq!(p[0].title, "T", "{cut}");
        }
    }
    #[test] fn skips_bad_programme() {
        let (r, _, p) = read(br#"<tv><programme start="garbage" stop="20261108183000 +0000" channel="a"><title>Bad</title></programme>
<programme start="20261108180000 +0000" stop="20261108183000 +0000" channel="a"><title>Good</title></programme></tv>"#);
        assert_eq!(r.unwrap(), 1);
        assert_eq!(p.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Good"]);
    }
    #[test] fn title_line_breaks_become_spaces() { assert_eq!(one("<title>Line One:\n   The Second  Line\r\n</title>").title, "Line One: The Second Line") }
    #[test] fn encodings_named_in_the_header() {
        let body = |enc: &str| format!(r#"<?xml version="1.0" encoding="{enc}"?><tv><channel id="a"><display-name>Télé</display-name></channel></tv>"#);
        let latin1: Vec<u8> = body("ISO-8859-1").chars().map(|c| c as u8).collect();
        assert_eq!(read(&latin1).1[0].display_names, ["Télé"]);
        let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain(body("UTF-16").encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(read(&utf16).1[0].display_names, ["Télé"]);
        let bom: Vec<u8> = [0xef, 0xbb, 0xbf].into_iter().chain(body("UTF-8").bytes()).collect();
        assert_eq!(read(&bom).1[0].display_names, ["Télé"]);
    }
    #[test] fn a_wrong_byte_does_not_lose_the_guide() {
        let mut xml = br#"<tv><channel id="a"><display-name>T"#.to_vec();
        xml.push(0xe9);
        xml.extend_from_slice("lé ✓</display-name></channel></tv>".as_bytes());
        for chunk in [1, 3, 8192] {
            let mut c = Vec::new();
            parse(std::io::BufReader::with_capacity(chunk, &xml[..]), |x| c.push(x), |_| {}).unwrap();
            assert_eq!(c[0].display_names, ["T\u{fffd}lé ✓"]);
        }
    }
    #[test] fn a_tag_inside_a_title_is_an_error() { assert!(read(b"<tv><programme><title>a<br/>b</title></programme></tv>").0.is_err()) }
}
