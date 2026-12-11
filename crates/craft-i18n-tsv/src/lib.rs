//! English-as-key TSV catalogs for the fleet's Rust apps.
//!
//! The catalogs live in each app (`i18n/<locale>.tsv`), embedded with
//! `include_str!` and handed to [`init`] once at startup:
//!
//! ```ignore
//! pub static I18N: &[(&str, &str)] = &[
//!     ("en", include_str!("../i18n/en.tsv")),
//!     ("de", include_str!("../i18n/de.tsv")),
//! ];
//!
//! pub fn init() {
//!     craft_i18n_tsv::init(I18N, craft_i18n_tsv::Lang::ALL);
//! }
//! ```
//!
//! After `init`, [`t`] / [`tc`] / [`tid`] / [`trn`] / [`fmt`] answer for any
//! locale. Lookup never fails: requested locale, then English, then the key
//! itself. Before `init` every lookup returns its key, so a library crate can
//! call these without knowing whether the app has started.
//!
//! Row format `context\tsource\ttranslation`: `#` comments, BOM and CR
//! tolerated, `\\`, `\n`, `\t` escapes, duplicates keep the first, and a
//! translation must carry the source's `{name}` placeholders.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::unimplemented, clippy::todo)]

use std::collections::HashMap;
use std::sync::OnceLock;

/// The seven fleet locales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    De,
    Fr,
    Es,
    Ja,
    Ko,
    Zh,
}

/// English is the default: a struct built without an explicit locale still
/// renders its English source text.
impl Default for Lang {
    fn default() -> Self {
        Self::En
    }
}

impl Lang {
    /// Every locale the catalogs may cover, English first.
    pub const ALL: [Self; 7] = [
        Self::En,
        Self::De,
        Self::Fr,
        Self::Es,
        Self::Ja,
        Self::Ko,
        Self::Zh,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::De => "de",
            Self::Fr => "fr",
            Self::Es => "es",
            Self::Ja => "ja",
            Self::Ko => "ko",
            Self::Zh => "zh",
        }
    }

    /// Name in its own language, ASCII only: the bundled UI fonts draw
    /// Latin, so a CJK name would render as boxes.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::De => "Deutsch",
            Self::Fr => "Francais",
            Self::Es => "Espanol",
            Self::Ja => "Nihongo",
            Self::Ko => "Hangugeo",
            Self::Zh => "Zhongwen",
        }
    }

    /// Parse a saved code or system tag: case-insensitive, `_` or `-`
    /// separators, region and script stripped. Unknown tags are English.
    pub fn from_code(code: &str) -> Self {
        let base = code
            .trim()
            .split(['-', '_'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match base.as_str() {
            "de" => Self::De,
            "fr" => Self::Fr,
            "es" => Self::Es,
            "ja" => Self::Ja,
            "ko" => Self::Ko,
            "zh" => Self::Zh,
            _ => Self::En,
        }
    }

    /// How many plural forms this locale's rows carry (CLDR order).
    fn forms(self) -> usize {
        match self {
            Self::Ja | Self::Ko | Self::Zh => 1,
            _ => 2,
        }
    }

    /// Cardinal form index for a whole count.
    fn plural_form(self, n: i64) -> usize {
        match self {
            Self::Ja | Self::Ko | Self::Zh => 0,
            Self::Fr => {
                if n == 0 || n == 1 {
                    0
                } else {
                    1
                }
            }
            _ => {
                if n == 1 {
                    0
                } else {
                    1
                }
            }
        }
    }
}

/// One parsed row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    context: String,
    source: String,
    translation: String,
}

fn parse_row(line: &str, forms: usize) -> Result<Entry, String> {
    let columns: Vec<&str> = line.split('\t').collect();
    let [context, source, translation] = columns.as_slice() else {
        return Err(format!("{} columns; expected 3", columns.len()));
    };
    if line
        .chars()
        .any(|c| c != '\t' && (c.is_control() || c == '\u{feff}'))
    {
        return Err("invisible character in the row".to_string());
    }
    let row = Entry {
        context: unescape(context)?,
        source: unescape(source)?,
        translation: unescape(translation)?,
    };
    if row.source.is_empty() || row.translation.is_empty() {
        return Err("empty source text or translation".to_string());
    }
    match row.context.as_str() {
        "@id" => {}
        "@plural" => check_plural(&row.source, &row.translation, forms)?,
        c if c.starts_with('@') => return Err(format!("unknown reserved context {c:?}")),
        _ => {
            if placeholders(&row.source) != placeholders(&row.translation) {
                return Err("placeholders differ from the source text".to_string());
            }
        }
    }
    Ok(row)
}

fn check_plural(source: &str, translation: &str, forms: usize) -> Result<(), String> {
    let english: Vec<&str> = source.split('|').collect();
    let [one, other] = english.as_slice() else {
        return Err("plural source text must be one|other".to_string());
    };
    if one.is_empty() || other.is_empty() || placeholders(one) != placeholders(other) {
        return Err("plural source forms must be nonempty with the same placeholders".to_string());
    }
    let translated: Vec<&str> = translation.split('|').collect();
    if translated.len() != forms || translated.iter().any(|f| f.is_empty()) {
        return Err(format!("expected {forms} nonempty plural forms"));
    }
    if translated
        .iter()
        .any(|f| placeholders(f) != placeholders(other))
    {
        return Err("plural form placeholders differ from the source text".to_string());
    }
    Ok(())
}

/// `{name}` placeholder names, sorted: translations may reorder them.
fn placeholders(text: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some((_, after)) = rest.split_once('{') {
        let Some((name, tail)) = after.split_once('}') else {
            break;
        };
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            names.push(name);
        }
        rest = tail;
    }
    names.sort_unstable();
    names
}

fn unescape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => return Err(format!("unknown escape \\{other}")),
            None => return Err("trailing backslash".to_string()),
        }
    }
    Ok(out)
}

struct Parsed {
    rows: Vec<Entry>,
    problems: Vec<String>,
}

/// A parsed catalog set. Build one to use a specific set of catalogs (tests,
/// a second window with its own language), or rely on the global installed by
/// [`init`] through the free functions.
pub struct I18n {
    catalogs: HashMap<Lang, Parsed>,
    offered: Vec<Lang>,
    system: Lang,
}

impl I18n {
    /// Parse `(locale code, TSV text)` pairs. A code the crate does not know is
    /// reported as a problem and skipped.
    pub fn new(catalogs: &[(&str, &str)], offered: &[Lang]) -> (Self, Vec<String>) {
        let mut map = HashMap::new();
        let mut problems: Vec<String> = Vec::new();
        for (code, text) in catalogs {
            let lang = Lang::from_code(code);
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            let mut rows: Vec<Entry> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut local: Vec<String> = Vec::new();
            for (i, line) in text.split('\n').enumerate() {
                let line = line.strip_suffix('\r').unwrap_or(line);
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                match parse_row(line, lang.forms()) {
                    Ok(row) if !seen.insert((row.context.clone(), row.source.clone())) => {
                        local.push(format!("line {}: defined twice; the first is kept", i + 1));
                    }
                    Ok(row) => rows.push(row),
                    Err(e) => local.push(format!("line {}: {e}", i + 1)),
                }
            }
            for p in &local {
                problems.push(format!("{code}: {p}"));
            }
            map.insert(
                lang,
                Parsed {
                    rows,
                    problems: local,
                },
            );
        }
        let system = system_from_env(offered);
        (
            Self {
                catalogs: map,
                offered: offered.to_vec(),
                system,
            },
            problems,
        )
    }

    fn lookup(&self, lang: Lang, context: &str, key: &str) -> Option<String> {
        for probe in [lang, Lang::En] {
            let Some(parsed) = self.catalogs.get(&probe) else {
                continue;
            };
            if !context.is_empty() {
                if let Some(hit) = parsed
                    .rows
                    .iter()
                    .find(|r| r.context == context && r.source == key)
                {
                    return Some(hit.translation.clone());
                }
            }
            if let Some(hit) = parsed
                .rows
                .iter()
                .find(|r| r.context.is_empty() && r.source == key)
            {
                return Some(hit.translation.clone());
            }
        }
        None
    }

    /// English-as-key lookup. Never fails.
    pub fn t(&self, lang: Lang, key: &str) -> String {
        self.lookup(lang, "", key)
            .unwrap_or_else(|| key.to_string())
    }

    /// Lookup with context: a `menu` row wins over the plain row.
    pub fn tc(&self, lang: Lang, context: &str, key: &str) -> String {
        self.lookup(lang, context, key)
            .unwrap_or_else(|| key.to_string())
    }

    /// An `@id` row (a stable command id), else English.
    pub fn tid(&self, lang: Lang, id: &str) -> String {
        self.lookup(lang, "@id", id)
            .unwrap_or_else(|| id.to_string())
    }

    /// Plural lookup: `one` and `other` are the English forms, `n` picks the
    /// locale's form and fills `{n}` with plain digits.
    pub fn trn(&self, lang: Lang, one: &str, other: &str, n: i64) -> String {
        let key = format!("{one}|{other}");
        let template = self.lookup(lang, "@plural", &key);
        let pick = template.as_deref().unwrap_or(&key);
        let forms: Vec<&str> = pick.split('|').collect();
        let idx = lang.plural_form(n).min(forms.len().saturating_sub(1));
        let form = forms.get(idx).unwrap_or(&other);
        form.replace("{n}", &n.to_string())
    }

    pub fn offered(&self) -> &[Lang] {
        &self.offered
    }

    #[allow(clippy::unused_self)]
    pub fn system_lang(&self) -> Lang {
        self.system
    }

    /// Every problem found while parsing the catalogs.
    pub fn check_all(&self) -> Vec<String> {
        let mut langs: Vec<Lang> = self.catalogs.keys().copied().collect();
        langs.sort_by_key(|l| *l as u8);
        let mut out = Vec::new();
        for lang in langs {
            if let Some(parsed) = self.catalogs.get(&lang) {
                for p in &parsed.problems {
                    out.push(format!("{}: {p}", lang.code()));
                }
            }
        }
        out
    }
}

static ENGINE: OnceLock<I18n> = OnceLock::new();

/// Install the catalogs for the free functions. Call once, early, before the
/// first drawn frame; a second call is ignored.
pub fn init(catalogs: &[(&str, &str)], offered: &[Lang]) {
    let (engine, problems) = I18n::new(catalogs, offered);
    let _ = ENGINE.set(engine);
    for p in &problems {
        eprintln!("translation catalog: {p}");
    }
}

/// English-as-key lookup against the installed catalogs. Never fails.
pub fn t(lang: Lang, key: &str) -> String {
    ENGINE.get().map_or_else(
        || key.to_string(),
        |e| e.lookup(lang, "", key).unwrap_or_else(|| key.to_string()),
    )
}

/// Lookup with context against the installed catalogs.
pub fn tc(lang: Lang, context: &str, key: &str) -> String {
    ENGINE.get().map_or_else(
        || key.to_string(),
        |e| {
            e.lookup(lang, context, key)
                .unwrap_or_else(|| key.to_string())
        },
    )
}

/// An `@id` row against the installed catalogs, else English.
pub fn tid(lang: Lang, id: &str) -> String {
    ENGINE.get().map_or_else(
        || id.to_string(),
        |e| e.lookup(lang, "@id", id).unwrap_or_else(|| id.to_string()),
    )
}

/// Plural lookup against the installed catalogs.
pub fn trn(lang: Lang, one: &str, other: &str, n: i64) -> String {
    ENGINE.get().map_or_else(
        || {
            let pick = if lang.plural_form(n) == 0 { one } else { other };
            pick.replace("{n}", &n.to_string())
        },
        |e| e.trn(lang, one, other, n),
    )
}

/// True for a character in a right-to-left script.
fn is_rtl(c: char) -> bool {
    matches!(c,
        '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FB4F}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

/// Wrap a value in a first-strong isolate when it holds right-to-left text.
fn isolate(value: &str) -> String {
    let dirty = value.chars().any(|c| {
        is_rtl(c)
            || matches!(
                c,
                '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
            )
    });
    if dirty {
        format!("\u{2068}{value}\u{2069}")
    } else {
        value.to_string()
    }
}

/// Fill `{name}` placeholders in one pass. Unknown names stay literal.
pub fn fmt(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + args.len() * 8);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(rest.get(..open).unwrap_or(""));
        let tail = rest.get(open + 1..).unwrap_or("");
        match tail.find('}') {
            Some(close) => {
                let name = tail.get(..close).unwrap_or("");
                match args.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => out.push_str(&isolate(v)),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = tail.get(close + 1..).unwrap_or("");
            }
            None => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Pick the interface locale from candidate tags: the first offered match
/// wins, otherwise English.
pub fn match_tags<'a, I>(tags: I, offered: &[Lang]) -> Lang
where
    I: IntoIterator<Item = &'a str>,
{
    for tag in tags {
        if tag.trim().is_empty() {
            continue;
        }
        let lang = Lang::from_code(tag);
        if offered.contains(&lang) {
            return lang;
        }
    }
    Lang::En
}

fn system_from_env(offered: &[Lang]) -> Lang {
    let mut candidates: Vec<String> = Vec::new();
    for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            candidates.extend(val.split(':').map(str::to_string));
        }
    }
    if let Some(tag) = sys_locale::get_locale() {
        candidates.push(tag);
    }
    match_tags(candidates.iter().map(String::as_str), offered)
}

/// The machine's preferred interface locale, English when nothing matches.
pub fn system_lang() -> Lang {
    ENGINE.get().map_or(Lang::En, |e| e.system)
}

/// The locales the app offers, as passed to [`init`].
pub fn offered() -> &'static [Lang] {
    ENGINE.get().map_or(&[], |e| e.offered.as_slice())
}

/// Every problem found while parsing the catalogs (`<locale>: line N: ...`).
pub fn check_all() -> Vec<String> {
    match ENGINE.get() {
        Some(engine) => {
            let mut langs: Vec<Lang> = engine.catalogs.keys().copied().collect();
            langs.sort_by_key(|l| *l as u8);
            let mut out = Vec::new();
            for lang in langs {
                if let Some(parsed) = engine.catalogs.get(&lang) {
                    for p in &parsed.problems {
                        out.push(format!("{}: {p}", lang.code()));
                    }
                }
            }
            out
        }
        None => Vec::new(),
    }
}

/// Debug-audit wrapper: every line in `[[...]]` marks, so text drawn without
/// the marks never went through translation.
pub fn pseudo(text: &str) -> String {
    text.split('\n')
        .map(|line| format!("[[]]{line}[]]"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    const EN: &str = "\tOpen file\tOpen file\n@plural\t{n} item|{n} items\t{n} item|{n} items\n";
    const DE: &str =
        "\tOpen file\tDatei oeffnen\n@plural\t{n} item|{n} items\t{n} Element|{n} Elemente\n";
    const JA: &str = "\tOpen file\tFueru wo hiraku\n@plural\t{n} item|{n} items\t{n} item\n";

    fn engine() -> I18n {
        let (i18n, problems) =
            I18n::new(&[("en", EN), ("de", DE), ("ja", JA)], &[Lang::En, Lang::De]);
        assert!(problems.is_empty(), "{problems:?}");
        i18n
    }

    #[test]
    fn catalogs_parse_clean_and_lookups_fall_back() {
        let i18n = engine();
        assert!(i18n.check_all().is_empty(), "{:?}", i18n.check_all());
        assert_eq!(i18n.t(Lang::De, "Open file"), "Datei oeffnen");
        assert_eq!(i18n.t(Lang::Fr, "Open file"), "Open file");
        assert_eq!(i18n.t(Lang::De, "No such key"), "No such key");
        assert_eq!(i18n.t(Lang::En, "Open file"), "Open file");
    }

    #[test]
    fn plurals_follow_the_locale_form_count() {
        let i18n = engine();
        assert_eq!(i18n.trn(Lang::En, "{n} item", "{n} items", 1), "1 item");
        // German: 0 takes the plural form.
        assert_eq!(i18n.trn(Lang::De, "{n} item", "{n} items", 0), "0 Elemente");
        assert_eq!(i18n.trn(Lang::Ja, "{n} item", "{n} items", 7), "7 item");
    }

    #[test]
    fn broken_rows_are_reported_not_fatal() {
        let bad = "\tBad {name}\tSchlecht {other}\n\tDup\tA\n\tDup\tB\nNoTabs\n";
        let (i18n, problems) = I18n::new(&[("en", EN), ("de", bad)], &[Lang::En]);
        assert!(problems.iter().any(|p| p.contains("placeholders differ")));
        assert!(problems.iter().any(|p| p.contains("defined twice")));
        // A row that did parse still answers; a missing one falls back to English.
        assert_eq!(i18n.t(Lang::De, "Dup"), "A");
        assert_eq!(i18n.t(Lang::De, "Open file"), "Open file");
    }

    #[test]
    fn offered_and_system_matching_ignore_unoffered_locales() {
        let i18n = engine();
        assert_eq!(i18n.offered(), &[Lang::En, Lang::De]);
        assert_eq!(
            match_tags(["fr-FR", "de-AT"], &[Lang::En, Lang::De]),
            Lang::De
        );
        assert_eq!(match_tags(["ja-JP"], &[Lang::En, Lang::De]), Lang::En);
    }

    #[test]
    fn fmt_fills_placeholders_and_isolates_rtl() {
        assert_eq!(
            fmt("Move {a} to {b}", &[("a", "x"), ("b", "y")]),
            "Move x to y"
        );
        assert_eq!(fmt("{a} {b}", &[("a", "x")]), "x {b}");
        let rtl = fmt("{f} ready", &[("f", "\u{05E9}\u{05D9}\u{05E8}")]);
        assert!(rtl.starts_with('\u{2068}'));
    }
}
