//! English-keyed translation catalogs for the back-office crafts.
//!
//! English is the key. Each craft (and this crate) keeps its German in a
//! `de.tsv` in the storytold/craft-i18n catalog format and embeds it with
//! `include_str!`:
//!
//! ```text
//! # comment
//! context <TAB> English source text <TAB> German
//! ```
//!
//! `context` is usually empty; escapes are `\n`, `\t` and `\\`; `{name}`
//! placeholders must appear on both sides. Text without an entry shows in
//! English. The files can move to craft-i18n unchanged.
//!
//! This is a small reader rather than craft-i18n itself on purpose: craft-i18n
//! pins ICU 2.3, which conflicts with the ICU 2.4 that several crafts already
//! lock through their network crates, and the crafts only need lookup.
//!
//! The language is one process-wide switch ([`set_german`]): the shells set it
//! from their language setting every frame, and SMBCraft sets it for all
//! embedded crafts at once, so widgets deep inside a craft need no language
//! argument.
//!
//! ```ignore
//! static DE: LazyLock<Catalog> =
//!     LazyLock::new(|| Catalog::german(include_str!("../i18n/de.tsv")));
//! ui.button(DE.tr("Save"));
//! ```

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

static GERMAN: AtomicBool = AtomicBool::new(false);

/// Show German from now on (`false`: English).
pub fn set_german(on: bool) {
    GERMAN.store(on, Ordering::Relaxed);
}

/// Whether German is selected.
pub fn german() -> bool {
    GERMAN.load(Ordering::Relaxed)
}

/// One craft's German catalog.
pub struct Catalog {
    /// (context, English) to German.
    entries: HashMap<(String, String), String>,
    problems: Vec<String>,
}

fn unescape(field: &str) -> Option<String> {
    let mut out = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            _ => return None,
        }
    }
    Some(out)
}

/// The `{name}` placeholders of a text, sorted.
fn placeholders(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else { break };
        let name = &after[..end];
        if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            out.push(name);
        }
        rest = &after[end + 1..];
    }
    out.sort_unstable();
    out
}

impl Catalog {
    /// A catalog from German TSV text. Lines that do not parse are left out
    /// and listed in [`Catalog::problems`].
    pub fn german(tsv: &str) -> Catalog {
        let mut entries = HashMap::new();
        let mut problems = Vec::new();
        for (n, line) in tsv.lines().enumerate() {
            let n = n + 1;
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            let [context, en, de] = cols.as_slice() else {
                problems.push(format!(
                    "line {n}: expected 3 columns, found {}",
                    cols.len()
                ));
                continue;
            };
            let (Some(context), Some(en), Some(de)) =
                (unescape(context), unescape(en), unescape(de))
            else {
                problems.push(format!("line {n}: unknown escape"));
                continue;
            };
            if en.is_empty() || de.is_empty() {
                problems.push(format!("line {n}: empty text"));
                continue;
            }
            if placeholders(&en) != placeholders(&de) {
                problems.push(format!("line {n}: placeholders differ: {en}"));
                continue;
            }
            if entries.insert((context, en.clone()), de).is_some() {
                problems.push(format!("line {n}: duplicate entry: {en}"));
            }
        }
        Catalog { entries, problems }
    }

    /// `en` in the selected language.
    pub fn tr<'a>(&'a self, en: &'a str) -> &'a str {
        self.tr_in(german(), en)
    }

    /// `en` in German when `de`, else English, whatever the switch says.
    pub fn tr_in<'a>(&'a self, de: bool, en: &'a str) -> &'a str {
        if !de {
            return en;
        }
        self.entries
            .get(&(String::new(), en.to_string()))
            .map_or(en, String::as_str)
    }

    /// `en` in the selected language with its `{name}` placeholders filled
    /// from `args`, so a translation may put them in another order.
    pub fn trf(&self, en: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        self.trf_in(german(), en, args)
    }

    /// [`Catalog::trf`] in German when `de`, else English.
    pub fn trf_in(&self, de: bool, en: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        let mut out = self.tr_in(de, en).to_string();
        for (name, value) in args {
            out = out.replace(&format!("{{{name}}}"), &value.to_string());
        }
        out
    }

    /// What is wrong in the catalog; empty when it is clean. Each craft's
    /// tests assert this.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Whether `en` has a German entry.
    pub fn has(&self, en: &str) -> bool {
        self.entries.contains_key(&(String::new(), en.to_string()))
    }
}

/// craft-biz-ui's own catalog: the shared widgets and shells.
pub static OWN: LazyLock<Catalog> =
    LazyLock::new(|| Catalog::german(include_str!("../i18n/de.tsv")));

/// craft-biz-ui's own text in the selected language.
pub(crate) fn tr(en: &'static str) -> &'static str {
    OWN.tr(en)
}

/// craft-biz-ui's own text with `{name}` placeholders filled.
pub(crate) fn trf(en: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    OWN.trf(en, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_catalog_is_clean() {
        assert!(OWN.problems().is_empty(), "{:?}", OWN.problems());
        assert!(OWN.has("Ready"));
        assert_ne!(OWN.tr_in(true, "Ready"), "Ready");
        assert_eq!(OWN.tr_in(false, "Ready"), "Ready");
        assert_eq!(OWN.tr_in(true, "No such text 123"), "No such text 123");
    }

    #[test]
    fn placeholders_fill_in_the_translated_order() {
        let c = Catalog::german("\t{n} of {total}\tvon {total}: {n}\n");
        let args: &[(&str, &dyn std::fmt::Display)] = &[("n", &2), ("total", &5)];
        assert_eq!(c.trf_in(true, "{n} of {total}", args), "von 5: 2");
        assert_eq!(c.trf_in(false, "{n} of {total}", args), "2 of 5");
    }

    #[test]
    fn broken_lines_are_reported_not_used() {
        let c = Catalog::german(
            "# head\n\tA\tB\tC\n\tX {a}\tY {b}\n\tBad\\q\tZ\n\tOk\tGut\n\tOk\tNochmal\n",
        );
        assert_eq!(c.problems().len(), 4, "{:?}", c.problems());
        assert!(c.has("Ok"));
        assert_eq!(c.tr_in(true, "X {a}"), "X {a}");
        assert_eq!(c.tr_in(true, "Bad\\q"), "Bad\\q");
    }

    #[test]
    fn escapes_round_trip() {
        let c = Catalog::german("\tLine\\none\\ttab \\\\\tZeile\\neins\n");
        assert_eq!(c.tr_in(true, "Line\none\ttab \\"), "Zeile\neins");
    }
}
