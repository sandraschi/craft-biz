//! English-keyed translation catalogs for the crafts, on `craft-i18n`
//! (storytold/craft-libs), the fleet's one translation engine.
//!
//! English is the key. Each craft (and this crate) keeps its translations in
//! `<code>.tsv` files in the craft-i18n row format and embeds them with
//! `include_str!`:
//!
//! ```text
//! # comment
//! context <TAB> English source text <TAB> translation
//! ```
//!
//! `context` is usually empty; escapes are `\n`, `\t` and `\\`; `{name}`
//! placeholders must appear on both sides (craft-i18n checks them). Text
//! without an entry shows in English. This is the StudioCraft pattern: the
//! engine lives in craft-i18n, and this module only keeps the small shape the
//! crafts were written against (`Catalog::tr`, `trf`, `set_german`), so call
//! sites do not care which engine is underneath.
//!
//! The language is one switch per UI thread ([`set_locale`], or the older
//! [`set_german`]): the shells set it from their language setting every frame,
//! and SMBCraft sets it for all embedded crafts at once, so widgets deep inside
//! a craft need no language argument.
//!
//! The suite locales are [`LOCALES`]: en, de, fr, es, ja, ko, zh. Code that
//! still holds German inline next to English (`if de { "Datei" } else {
//! "File" }`) goes through [`pick`], which keeps the inline German for de and
//! looks the English up in this crate's catalogs for the other locales.
//!
//! ```ignore
//! static DE: LazyLock<Catalog> =
//!     LazyLock::new(|| Catalog::german(include_str!("../i18n/de.tsv")));
//! ui.button(DE.tr("Save"));
//! ```

use std::cell::Cell;
use std::sync::LazyLock;

/// The suite locales, English first (the source language).
pub const LOCALES: [&str; 7] = ["en", "de", "fr", "es", "ja", "ko", "zh"];

thread_local! {
    // Per UI thread: a window renders on one thread, and parallel tests do
    // not switch each other's language.
    static LOCALE: Cell<u8> = const { Cell::new(0) };
}

/// `code` as one of [`LOCALES`]: `fr-FR` is `fr`, `jp` is `ja`; anything
/// else is `en`.
pub fn normalize(code: &str) -> &'static str {
    let lower = code.trim().to_ascii_lowercase();
    let prefix = lower.split(['-', '_', '.']).next().unwrap_or("en");
    match prefix {
        "jp" => "ja",
        "kr" => "ko",
        "cn" => "zh",
        p => LOCALES.iter().copied().find(|l| *l == p).unwrap_or("en"),
    }
}

/// The language's own name, for language menus.
pub fn display_name(code: &str) -> &'static str {
    match normalize(code) {
        "de" => "Deutsch",
        "fr" => "Fran\u{00e7}ais",
        "es" => "Espa\u{00f1}ol",
        "ja" => "\u{65e5}\u{672c}\u{8a9e}",
        "ko" => "\u{d55c}\u{ad6d}\u{c5b4}",
        "zh" => "\u{4e2d}\u{6587}",
        _ => "English",
    }
}

/// Whether `code` needs a CJK font (ja, ko, zh).
pub fn is_cjk(code: &str) -> bool {
    matches!(normalize(code), "ja" | "ko" | "zh")
}

/// The locales a language menu offers here: all of [`LOCALES`], with ja, ko
/// and zh only when a font for that script is installed (no tofu).
pub fn offered() -> Vec<&'static str> {
    let cjk = crate::theme::cjk_fonts_found();
    LOCALES
        .iter()
        .copied()
        .filter(|l| !is_cjk(l) || cjk.iter().any(|k| k.ends_with(l)))
        .collect()
}

/// Show `code` (one of [`LOCALES`], see [`normalize`]) from now on.
pub fn set_locale(code: &str) {
    let l = normalize(code);
    let i = LOCALES.iter().position(|x| *x == l).unwrap_or(0);
    LOCALE.with(|c| c.set(i as u8));
}

/// The selected locale, one of [`LOCALES`].
pub fn locale() -> &'static str {
    LOCALES
        .get(LOCALE.with(Cell::get) as usize)
        .copied()
        .unwrap_or("en")
}

/// Show German from now on (`false`: English).
pub fn set_german(on: bool) {
    set_locale(if on { "de" } else { "en" });
}

/// Whether German is selected.
pub fn german() -> bool {
    locale() == "de"
}

/// One craft's catalogs over a craft-i18n engine.
pub struct Catalog {
    engine: craft_i18n::I18n,
    langs: Vec<(&'static str, craft_i18n::Lang)>,
    problems: Vec<String>,
}

impl Catalog {
    /// A catalog from German TSV text (the craft-i18n row format). Lines
    /// that do not parse are left out and listed in [`Catalog::problems`].
    pub fn german(tsv: &'static str) -> Catalog {
        Catalog::new(&[("de", tsv)])
    }

    /// A catalog from `(code, tsv)` pairs, one per translated locale.
    pub fn new(catalogs: &[(&'static str, &'static str)]) -> Catalog {
        // craft-i18n takes a 'static table of catalogs: one small table per
        // craft, made once for the life of the process.
        let table: Vec<(&'static str, &'static str, &'static str)> = catalogs
            .iter()
            .map(|(code, tsv)| (*code, "", *tsv))
            .collect();
        let embedded: &'static craft_i18n::Embedded = Box::leak(table.into_boxed_slice());
        let codes: Vec<&str> = catalogs.iter().map(|(code, _)| *code).collect();
        let (engine, mut problems) = craft_i18n::I18n::new(embedded, &codes);
        problems.extend(engine.check_all());
        let langs = catalogs
            .iter()
            .filter_map(|(code, _)| engine.from_code(code).map(|l| (*code, l)))
            .collect();
        Catalog {
            engine,
            langs,
            problems,
        }
    }

    fn lang(&self, code: &str) -> Option<craft_i18n::Lang> {
        self.langs.iter().find(|(c, _)| *c == code).map(|(_, l)| *l)
    }

    /// `en` in the selected language.
    pub fn tr<'a>(&'a self, en: &'a str) -> &'a str {
        self.tr_code(locale(), en)
    }

    /// `en` in German when `de`, else English, whatever the switch says.
    pub fn tr_in<'a>(&'a self, de: bool, en: &'a str) -> &'a str {
        self.tr_code(if de { "de" } else { "en" }, en)
    }

    /// `en` in locale `code`; English when the catalog has no such locale
    /// or no row for `en`.
    pub fn tr_code<'a>(&'a self, code: &str, en: &'a str) -> &'a str {
        match self.lang(normalize(code)) {
            Some(l) => self.engine.t(l, en),
            None => en,
        }
    }

    /// `en` in the selected language with its `{name}` placeholders filled
    /// from `args`, so a translation may put them in another order.
    pub fn trf(&self, en: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        Self::fill(self.tr_code(locale(), en), args)
    }

    /// [`Catalog::trf`] in German when `de`, else English. Values go in
    /// without bidi isolate marks: the offered languages are left-to-right,
    /// and egui would draw the marks.
    pub fn trf_in(&self, de: bool, en: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        Self::fill(self.tr_in(de, en), args)
    }

    fn fill(text: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        let values: Vec<String> = args.iter().map(|(_, v)| v.to_string()).collect();
        let pairs: Vec<(&str, &str)> = args
            .iter()
            .zip(&values)
            .map(|((name, _), value)| (*name, value.as_str()))
            .collect();
        craft_i18n::fmt_plain(text, &pairs)
    }

    /// What is wrong in the catalog (bad rows, placeholders that differ);
    /// empty when it is clean. Each craft's tests assert this.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Whether `en` has a German entry.
    pub fn has(&self, en: &str) -> bool {
        self.has_in("de", en)
    }

    /// Whether `en` has an entry in locale `code`.
    pub fn has_in(&self, code: &str, en: &str) -> bool {
        self.lang(normalize(code))
            .is_some_and(|l| self.engine.get(l, "", en).is_some())
    }
}

/// craft-biz-ui's own catalogs: the shared widgets and shells.
pub static OWN: LazyLock<Catalog> = LazyLock::new(|| {
    Catalog::new(&[
        ("de", include_str!("../i18n/de.tsv")),
        ("fr", include_str!("../i18n/fr.tsv")),
        ("es", include_str!("../i18n/es.tsv")),
        ("ja", include_str!("../i18n/ja.tsv")),
        ("ko", include_str!("../i18n/ko.tsv")),
        ("zh", include_str!("../i18n/zh.tsv")),
    ])
});

/// craft-biz-ui's own text in the selected language.
pub(crate) fn tr(en: &'static str) -> &'static str {
    OWN.tr(en)
}

/// craft-biz-ui's own text with `{name}` placeholders filled.
pub(crate) fn trf(en: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    OWN.trf(en, args)
}

/// Inline German for de, English for en, and for the other locales the
/// row for `en` in craft-biz-ui's catalogs (English when there is none).
pub fn pick(de: &'static str, en: &'static str) -> &'static str {
    match locale() {
        "de" => de,
        "en" => en,
        l => OWN.tr_code(l, en),
    }
}

/// [`pick`] for text that is not `'static`.
pub fn pick_string(de: &str, en: &str) -> String {
    match locale() {
        "de" => de.to_string(),
        "en" => en.to_string(),
        l => OWN.tr_code(l, en).to_string(),
    }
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
        for code in ["fr", "es", "ja", "ko", "zh"] {
            assert!(OWN.has_in(code, "Ready"), "{code}");
            assert_ne!(OWN.tr_code(code, "Ready"), "Ready", "{code}");
        }
    }

    #[test]
    fn locales_normalize() {
        assert_eq!(normalize("fr-FR"), "fr");
        assert_eq!(normalize("jp"), "ja");
        assert_eq!(normalize("xx"), "en");
        assert!(is_cjk("zh-CN"));
        assert!(!is_cjk("de"));
    }

    #[test]
    fn placeholders_fill_in_the_translated_order_without_marks() {
        let c = Catalog::german("\t{n} of {total}\tvon {total}: {n}\n");
        let args: &[(&str, &dyn std::fmt::Display)] = &[("n", &2), ("total", &5)];
        assert_eq!(c.trf_in(true, "{n} of {total}", args), "von 5: 2");
        assert_eq!(c.trf_in(false, "{n} of {total}", args), "2 of 5");
    }

    #[test]
    fn placeholder_mismatch_is_reported() {
        let c = Catalog::german("\tX {a}\tY {b}\n\tOk\tGut\n");
        assert!(
            !c.problems().is_empty(),
            "a row with other placeholders is a problem"
        );
        assert_eq!(c.tr_in(true, "Ok"), "Gut");
    }
}
