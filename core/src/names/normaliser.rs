//! Name clean-up rules, applied to channel names and guide names alike so they compare equal (1.5's NameNormaliser.kt).
use super::display_name::{find_ignoring_case, is_ws};
use crate::db::rows::NameRuleRow;
use crate::model::{NameRuleType, named};
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

named!(
    /// Built-in rules, stored by name in a rule's pattern. Declaration order is the default rule order: QualitySuffix only strips
    /// trailing tokens, so it runs after the rules that remove trailing noise.
    BuiltinRule { CountryPrefix = "COUNTRY_PREFIX", Brackets = "BRACKETS", Vip = "VIP", PlusOne = "PLUS_ONE", QualitySuffix = "QUALITY_SUFFIX" });

/// Runs of spaces as one, none at the ends.
pub(crate) fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if is_ws(c) { gap = true; continue; }
        if gap && !out.is_empty() { out.push(' '); }
        gap = false;
        out.push(c);
    }
    out
}

/// Most names have nothing for a rule to find: a plain look first spares the pattern.
pub fn apply_builtin(rule: BuiltinRule, s: &str) -> Cow<'_, str> {
    // `UK:`, `|UK|`, `[UK]`, `UK -`: an upper-case 2–3 letter code at the start.
    static COUNTRY_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\s\p{Z}]*(?:\|[A-Z]{2,3}\||\[[A-Z]{2,3}\]|[A-Z]{2,3}[\s\p{Z}]*[:|]|[A-Z]{2,3}[\s\p{Z}]+-)[\s\p{Z}]*").unwrap());
    static QUALITY_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:[\s\p{Z}\-|]+(?:FHD|UHD|HD|SD|4K))+[\s\p{Z}]*$").unwrap());
    static PLUS_ONE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| fancy_regex::Regex::new(r"[\s\p{Z}]*\+[\s\p{Z}]*1(?!\d)").unwrap());
    static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)|\[[^\]]*\]|\{[^}]*\}").unwrap());
    static VIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[VIP\]|\bVIP\b").unwrap());
    match rule {
        BuiltinRule::CountryPrefix => COUNTRY_PREFIX.replace_all(s, ""),
        BuiltinRule::QualitySuffix => QUALITY_SUFFIX.replace_all(s, ""),
        BuiltinRule::PlusOne if s.contains('+') => PLUS_ONE.replace_all(s, " "),
        BuiltinRule::Brackets if s.contains(['(', '[', '{']) => BRACKETS.replace_all(s, " "),
        BuiltinRule::Vip if find_ignoring_case(s, "vip").is_some() => VIP.replace_all(s, " "),
        _ => s.into(),
    }
}

enum Step {
    Builtin(BuiltinRule),
    Replace(String, String),
    /// The flag: the pattern ran away once, so it is left alone from then on.
    Regex(Box<fancy_regex::Regex>, String, AtomicBool),
}

/// Java's replacement text: `$1`, `${name}`, and `\` before a literal character. None where Java would throw.
fn expand(out: &mut String, with: &str, c: &fancy_regex::Captures<str>, re: &fancy_regex::Regex) -> Option<()> {
    let mut it = with.chars().peekable();
    while let Some(ch) = it.next() {
        match ch {
            '\\' => out.push(it.next()?),
            '$' => {
                let n = if it.next_if_eq(&'{').is_some() {
                    let mut name = String::new();
                    loop { match it.next()? { '}' => break, x => name.push(x) } }
                    re.capture_names().position(|x| x == Some(name.as_str()))?
                } else {
                    let mut n = it.next()?.to_digit(10)? as usize;
                    // Further digits only while such a group exists.
                    while let Some(d) = it.peek().and_then(|d| d.to_digit(10)) {
                        let more = n * 10 + d as usize;
                        if more >= re.captures_len() { break; }
                        n = more;
                        it.next();
                    }
                    n
                };
                if n >= re.captures_len() { return None; }
                if let Some(g) = c.get(n) { out.push_str(g.as_str()); }
            }
            x => out.push(x),
        }
    }
    Some(())
}

/// Java's `replaceAll`. Ok(None) keeps the name: the replacement text is wrong.
fn replace_all(re: &fancy_regex::Regex, s: &str, with: &str) -> fancy_regex::Result<Option<String>> {
    let (mut out, mut copied, mut from) = (String::new(), 0, 0);
    while from <= s.len() {
        let Some(c) = re.captures_from_pos(s, from)? else { break };
        let Some(m) = c.get(0) else { break };
        out.push_str(&s[copied..m.start()]);
        if expand(&mut out, with, &c, re).is_none() { return Ok(None); }
        copied = m.end();
        // After an empty match the search starts one character on.
        from = if m.start() == m.end() { m.end() + s[m.end()..].chars().next().map_or(1, char::len_utf8) } else { m.end() };
    }
    out.push_str(&s[copied..]);
    Ok(Some(out))
}

fn step(rule: &NameRuleRow) -> Option<Step> {
    let with = || rule.replacement.clone().unwrap_or_default();
    match rule.r#type {
        NameRuleType::Builtin => BuiltinRule::parse(&rule.pattern).map(Step::Builtin),
        NameRuleType::FindReplace => (!rule.pattern.is_empty()).then(|| Step::Replace(rule.pattern.clone(), with())),
        NameRuleType::Regex => fancy_regex::RegexBuilder::new(&rule.pattern).backtrack_limit(100_000).build().ok()
            .map(|re| Step::Regex(Box::new(re), with(), AtomicBool::new(false))),
    }
}

impl Step {
    fn apply(&self, s: String) -> String {
        match self {
            Step::Builtin(r) => match apply_builtin(*r, &s) { Cow::Owned(v) => v, Cow::Borrowed(_) => s },
            Step::Replace(find, with) => {
                let (mut out, mut rest) = (String::new(), s.as_str());
                while let Some((a, b)) = find_ignoring_case(rest, find) {
                    out.push_str(&rest[..a]);
                    out.push_str(with);
                    rest = &rest[b..];
                }
                out + rest
            }
            Step::Regex(re, with, off) => {
                if off.load(Ordering::Relaxed) { return s; }
                match replace_all(re, &s, with) {
                    Ok(v) => v.unwrap_or(s),
                    Err(_) => { off.store(true, Ordering::Relaxed); s }
                }
            }
        }
    }
}

/// A playlist's enabled name rules in order, then lower case with spaces collapsed.
pub struct NameNormaliser { steps: Vec<Step> }

impl NameNormaliser {
    pub fn new(rules: &[NameRuleRow]) -> Self {
        let mut on: Vec<&NameRuleRow> = rules.iter().filter(|r| r.enabled).collect();
        on.sort_by_key(|r| r.rule_order);
        Self { steps: on.into_iter().filter_map(step).collect() }
    }
    pub fn normalise(&self, name: &str) -> String {
        collapse_spaces(&self.steps.iter().fold(name.to_string(), |s, step| step.apply(s)).to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(order: i64, enabled: bool, r#type: NameRuleType, pattern: &str, replacement: &str) -> NameRuleRow {
        NameRuleRow { id: 0, provider_id: 1, rule_order: order, enabled, r#type, pattern: pattern.into(), replacement: Some(replacement.into()) }
    }
    fn builtins(off: Option<BuiltinRule>, first: i64) -> Vec<NameRuleRow> {
        BuiltinRule::ALL.iter().enumerate().map(|(i, r)| rule(first + i as i64, Some(*r) != off, NameRuleType::Builtin, r.name(), "")).collect()
    }
    fn check(rules: &[NameRuleRow], pairs: &[(&str, &str)]) {
        let n = NameNormaliser::new(rules);
        for (from, to) in pairs { assert_eq!(n.normalise(from), *to, "{from}") }
    }

    #[test] fn built_in_rules() {
        check(&builtins(None, 0), &[("UK: BBC One FHD", "bbc one"), ("|UK| ITV 1 HD", "itv 1"), ("[UK] Channel 4 +1", "channel 4"), ("Sky Sports (Backup) 4K", "sky sports"),
            ("[VIP] Dave", "dave"), ("UK - Film4", "film4")]);
    }
    #[test] fn disabled_rule_not_applied() { check(&builtins(Some(BuiltinRule::QualitySuffix), 0), &[("BBC One HD", "bbc one hd")]) }
    #[test] fn custom_regex_rule_runs_in_order() {
        let mut r = builtins(None, 1);
        r.push(rule(0, true, NameRuleType::Regex, "^SKY ", ""));
        check(&r, &[("SKY Atlantic", "atlantic")]);
    }
    #[test] fn find_replace_rule() {
        check(&[rule(0, true, NameRuleType::FindReplace, "&", "and")], &[("Tom & Jerry", "tom and jerry")]);
        check(&[rule(0, true, NameRuleType::FindReplace, "sky", "S$1")], &[("SKY sKy One", "s$1 s$1 one")]);
    }
    #[test] fn invalid_regex_ignored() {
        let mut r = builtins(None, 0);
        r.push(rule(9, true, NameRuleType::Regex, "([", ""));
        check(&r, &[("BBC One HD", "bbc one")]);
    }
    #[test] fn replacement_reads_as_java_does() {
        let re = |p, r| [rule(0, true, NameRuleType::Regex, p, r)];
        check(&re("(a)(b)", "$2$1x"), &[("ab", "bax")]);
        check(&re("(?<w>a)", r"${w}\$1"), &[("a", "a$1")]);
        check(&re("a*", "-"), &[("aab", "--b-")]);
        check(&re("(a)", "$2"), &[("a", "a")]); // no such group: the name stays
    }
    #[test] fn runaway_regex_ignored() {
        let n = NameNormaliser::new(&[rule(0, true, NameRuleType::Regex, r"^(a|a?)+(?=x)$", "")]);
        let long = "a".repeat(60) + "b";
        for _ in 0..1000 { assert_eq!(n.normalise(&long), long) }
    }
    #[test] fn suffix_rule_only_strips_trailing_tokens() { check(&builtins(None, 0), &[("HDTV Channel", "hdtv channel"), ("SHD News", "shd news")]) }
    #[test] fn quality_tag_before_other_noise() {
        check(&builtins(None, 0), &[("BBC One HD (Backup)", "bbc one"), ("Sky Sports F1 HD [Multi-Audio]", "sky sports f1"), ("ITV1 HD +1", "itv1"), ("Channel 4 HD+1", "channel 4")]);
    }
    #[test] fn non_breaking_spaces() { check(&builtins(None, 0), &[("BBC\u{a0}One\u{a0}HD", "bbc one")]) }
    #[test] fn collapses_whitespace() { check(&[], &[("  BBC   One ", "bbc one")]) }
}
