//! English-keyed translation catalogs for the back-office crafts, on
//! `craft-i18n` (storytold/craft-libs), the fleet's one translation engine.
//!
//! English is the key. Each craft (and this crate) keeps its German in a
//! `de.tsv` in the craft-i18n row format and embeds it with `include_str!`:
//!
//! ```text
//! # comment
//! context <TAB> English source text <TAB> German
//! ```
//!
//! `context` is usually empty; escapes are `\n`, `\t` and `\\`; `{name}`
//! placeholders must appear on both sides (craft-i18n checks them). Text
//! without an entry shows in English. This is the StudioCraft pattern: the
//! engine lives in craft-i18n, and this module only keeps the small shape the
//! crafts were written against (`Catalog::tr`, `trf`, `set_german`), so call
//! sites do not care which engine is underneath.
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

/// One craft's German catalog over a craft-i18n engine.
pub struct Catalog {
    engine: craft_i18n::I18n,
    de: craft_i18n::Lang,
    problems: Vec<String>,
}

impl Catalog {
    /// A catalog from German TSV text (the craft-i18n row format). Lines
    /// that do not parse are left out and listed in [`Catalog::problems`].
    pub fn german(tsv: &'static str) -> Catalog {
        // craft-i18n takes a 'static table of catalogs: one small table per
        // craft, made once for the life of the process.
        let embedded: &'static craft_i18n::Embedded = Box::leak(Box::new([("de", "", tsv)]));
        let (engine, mut problems) = craft_i18n::I18n::new(embedded, &["de"]);
        problems.extend(engine.check_all());
        let de = engine.from_code("de").unwrap_or(craft_i18n::Lang::EN);
        Catalog {
            engine,
            de,
            problems,
        }
    }

    /// `en` in the selected language.
    pub fn tr<'a>(&'a self, en: &'a str) -> &'a str {
        self.tr_in(german(), en)
    }

    /// `en` in German when `de`, else English, whatever the switch says.
    pub fn tr_in<'a>(&'a self, de: bool, en: &'a str) -> &'a str {
        if de {
            self.engine.t(self.de, en)
        } else {
            en
        }
    }

    /// `en` in the selected language with its `{name}` placeholders filled
    /// from `args`, so a translation may put them in another order.
    pub fn trf(&self, en: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        self.trf_in(german(), en, args)
    }

    /// [`Catalog::trf`] in German when `de`, else English. Values go in
    /// without bidi isolate marks: the offered languages are left-to-right,
    /// and egui would draw the marks.
    pub fn trf_in(&self, de: bool, en: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        let values: Vec<String> = args.iter().map(|(_, v)| v.to_string()).collect();
        let pairs: Vec<(&str, &str)> = args
            .iter()
            .zip(&values)
            .map(|((name, _), value)| (*name, value.as_str()))
            .collect();
        craft_i18n::fmt_plain(self.tr_in(de, en), &pairs)
    }

    /// What is wrong in the catalog (bad rows, placeholders that differ);
    /// empty when it is clean. Each craft's tests assert this.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Whether `en` has a German entry.
    pub fn has(&self, en: &str) -> bool {
        self.engine.get(self.de, "", en).is_some()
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
