//! The Help suite of the Craft Menu Bar Standard. The Command Palette is the
//! existing [`crate::palette`]; this module draws the other four dialogs:
//! Keyboard Shortcuts, Project Files & Docs, Licenses & Notices, About.

use crate::markdown::MarkdownCache;
use crate::theme::{self, semibold};
use egui::{Context, RichText, Ui};
use std::path::PathBuf;

/// The seven `HELP.md` sections every craft app has, by their standard heading
/// (CRAFT_MENU_BAR_STANDARD 2B.1).
pub const HELP_SECTIONS: [&str; 7] = [
    "Get Started",
    "Functions",
    "Usage (GUI, CLI & MCP)",
    "Tips & Tricks",
    "Common Pitfalls & Safety",
    "Planned Extensions",
    "Other Crafts",
];

/// Body text size in the Help dialogs at 100% zoom (2B.2).
const BODY_SIZE: f32 = 16.0;
/// Reading column: about 72 characters of body text.
const READING_WIDTH: f32 = 680.0;
/// Width of the Help Center tab list.
const TAB_WIDTH: f32 = 230.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    Shortcuts,
    Docs,
    Licenses,
    About,
    Preferences,
}

/// Facts shown in About and Licenses. Apps fill this from their build script.
#[derive(Debug, Clone, Default)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub description: String,
    pub license: String,
    pub repository: String,
    /// Short commit SHA at build time ("unknown" outside git).
    pub commit: String,
    /// Build date (YYYY-MM-DD).
    pub built: String,
    /// One line about memory safety that is true for this app.
    pub safety: String,
    /// Third-party crates: (name, version, license), from Cargo.lock at build time.
    pub third_party: Vec<(String, String, String)>,
}

/// One row of the shortcut sheet: (group, keys, what it does).
pub type ShortcutRow = (String, String, String);

/// The compiled-in `HELP.md` among an app's docs, if there is one. The shell
/// uses it for the tabbed Help Center when the app does not hand one over
/// through `SuiteApp::help_md`, so an app that lists its HELP.md under
/// Project Files & Docs gets filled Help tabs without more code.
pub fn embedded_help(docs: &[Doc]) -> Option<&'static str> {
    docs.iter()
        .find(|d| {
            d.path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("HELP.md"))
        })
        .and_then(|d| d.text)
}

/// A document for Help > Project Files & Docs.
#[derive(Debug, Clone)]
pub struct Doc {
    pub title: String,
    /// Where the file lives in the repository (shown, and read when `text` is None).
    pub path: PathBuf,
    /// Copy compiled into the binary, so an installed app has its docs too.
    pub text: Option<&'static str>,
}

impl Doc {
    pub fn embedded(title: &str, path: PathBuf, text: &'static str) -> Doc {
        Doc {
            title: title.into(),
            path,
            text: Some(text),
        }
    }
    pub fn file(title: &str, path: PathBuf) -> Doc {
        Doc {
            title: title.into(),
            path,
            text: None,
        }
    }
    fn load(&self) -> Result<String, String> {
        match self.text {
            Some(t) => Ok(t.to_string()),
            None => std::fs::read_to_string(&self.path)
                .map_err(|e| format!("{}: {e}", self.path.display())),
        }
    }
    fn available(&self) -> bool {
        self.text.is_some() || self.path.exists()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HelpTab {
    GetStarted,
    Functions,
    Usage,
    TipsTricks,
    PitfallsSafety,
    PlannedExtensions,
    Skills,
    OtherCrafts,
    #[default]
    Docs,
}

#[derive(Debug, Clone, Default)]
pub struct HelpSections {
    pub get_started: String,
    pub functions: String,
    pub usage: String,
    pub tips_tricks: String,
    pub pitfalls_safety: String,
    pub planned_extensions: String,
    pub other_crafts: String,
}

/// Split a `HELP.md` document by `## ` headings into the standard Help Center tabs.
pub fn parse_help_md(md: &str) -> HelpSections {
    let mut out = HelpSections::default();
    let mut current: Option<&'static str> = None;
    let mut buf = String::new();
    // A "What is X?" intro fills Get Started only when there is no Get Started heading.
    let mut intro = String::new();

    let flush =
        |sec: Option<&'static str>, text: &str, out: &mut HelpSections, intro: &mut String| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return;
            }
            let slot = match sec {
                Some("intro") => intro,
                Some("get_started") => &mut out.get_started,
                Some("functions") => &mut out.functions,
                Some("usage") => &mut out.usage,
                Some("tips") => &mut out.tips_tricks,
                Some("pitfalls") => &mut out.pitfalls_safety,
                Some("planned") => &mut out.planned_extensions,
                Some("other") => &mut out.other_crafts,
                _ => return,
            };
            // The first section for a tab wins: the standard sections come first, and a
            // later heading that happens to match (an old "## What Is X?") must not replace it.
            if slot.is_empty() {
                *slot = trimmed.to_string();
            }
        };

    for line in md.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            flush(current, &buf, &mut out, &mut intro);
            buf.clear();
            let h = heading.to_lowercase();
            // Leading numbering ("2. ") does not count; "what" only opens an intro heading
            // ("What is X?"), not one that merely contains the word.
            let bare = h.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ');
            current = if h.contains("get started") {
                Some("get_started")
            } else if bare.starts_with("what ") {
                Some("intro")
            } else if h.contains("function") {
                Some("functions")
            } else if h.contains("usage") {
                Some("usage")
            } else if h.contains("tip") {
                Some("tips")
            } else if h.contains("pitfall") || h.contains("safety") {
                Some("pitfalls")
            } else if h.contains("planned") {
                Some("planned")
            } else if h.contains("other craft") {
                Some("other")
            } else {
                None
            };
            buf.push_str(line);
            buf.push('\n');
        } else if current.is_some() {
            buf.push_str(line);
            buf.push('\n');
        }
    }
    flush(current, &buf, &mut out, &mut intro);
    if out.get_started.is_empty() {
        out.get_started = intro;
    }
    out
}

#[derive(Default)]
pub struct HelpState {
    pub open: Option<Dialog>,
    pub tab: HelpTab,
    filter: String,
    doc: Option<(String, Result<String, String>)>,
    skill: Option<(String, Result<String, String>)>,
    md: MarkdownCache,
}

impl HelpState {
    pub fn open(&mut self, d: Dialog) {
        self.open = Some(d);
        if d == Dialog::Docs {
            self.tab = HelpTab::Docs;
        }
        self.filter.clear();
    }
    pub fn open_tab(&mut self, tab: HelpTab) {
        self.tab = tab;
        self.open = Some(Dialog::Docs);
        self.filter.clear();
    }
    pub fn open_doc(&mut self, title: String, body: String) {
        self.doc = Some((title, Ok(body)));
        self.tab = HelpTab::Docs;
        self.open = Some(Dialog::Docs);
        self.filter.clear();
    }
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

/// What the preferences dialog changed.
#[derive(Debug, Default, Clone, Copy)]
pub struct PrefsChange {
    pub dark: Option<bool>,
    pub lang_en: Option<bool>,
    /// The locale picked (one of [`crate::catalog::LOCALES`]); `lang_en` is
    /// also set when it is de or en.
    pub lang: Option<&'static str>,
    pub zoom: Option<f32>,
}

/// The id of a Help dialog window, from its title.
pub(crate) fn window_id(title: &str) -> egui::Id {
    egui::Id::unique(format!("craft_help_{title}"))
}

/// The seven `HELP.md` sections a craft app must have (CRAFT_MENU_BAR_STANDARD 2B.1) that
/// `md` lacks, by their standard heading. For smoke tests.
pub fn missing_sections(md: &str) -> Vec<&'static str> {
    let s = parse_help_md(md);
    let have = [
        &s.get_started,
        &s.functions,
        &s.usage,
        &s.tips_tricks,
        &s.pitfalls_safety,
        &s.planned_extensions,
        &s.other_crafts,
    ];
    HELP_SECTIONS
        .iter()
        .zip(have)
        .filter(|(_, body)| body.trim().is_empty())
        .map(|(name, _)| *name)
        .collect()
}

/// A Help dialog: movable and resizable, opened in the middle of the main window, with room
/// around its content. `min` is the smallest size, shrunk to fit a small main window.
fn window(ctx: &Context, title: &str, min: egui::Vec2) -> egui::Window<'static> {
    let area = ctx.content_rect();
    let room = (area.size() - egui::vec2(24.0, 64.0)).max(egui::vec2(240.0, 160.0));
    egui::Window::new(
        RichText::new(title.to_string())
            .family(semibold())
            .size(17.0),
    )
    .id(window_id(title))
    .collapsible(false)
    .resizable(true)
    .frame(egui::Frame::window(&ctx.style_of(ctx.theme())).inner_margin(16.0))
    .pivot(egui::Align2::CENTER_CENTER)
    .default_pos(area.center())
    .min_size(min.min(room))
    .default_size(min.min(room))
    .constrain(true)
}

/// The Help Center opens at about 75% by 80% of the main window, never smaller than
/// 760 by 520 unless the main window itself is smaller.
fn help_center_size(ctx: &Context) -> egui::Vec2 {
    let area = ctx.content_rect().size();
    let room = (area - egui::vec2(24.0, 64.0)).max(egui::vec2(240.0, 160.0));
    egui::vec2(area.x * 0.75, area.y * 0.8)
        .max(egui::vec2(760.0, 520.0))
        .min(room)
}

/// Draw the open dialog (if any). Esc closes it.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &Context,
    st: &mut HelpState,
    info: &AppInfo,
    shortcuts: &[ShortcutRow],
    docs: &[Doc],
    lang_de: bool,
    dark: bool,
    zoom: f32,
) -> PrefsChange {
    show_center(
        ctx,
        st,
        info,
        shortcuts,
        docs,
        &[],
        None,
        lang_de,
        dark,
        zoom,
    )
}

/// Draw the open dialog with optional `HELP.md` sections and bundled skills. Esc closes it.
#[allow(clippy::too_many_arguments)]
pub fn show_center(
    ctx: &Context,
    st: &mut HelpState,
    info: &AppInfo,
    shortcuts: &[ShortcutRow],
    docs: &[Doc],
    skills: &[Doc],
    help_md: Option<&str>,
    lang_de: bool,
    dark: bool,
    zoom: f32,
) -> PrefsChange {
    let mut change = PrefsChange::default();
    // `lang_de` decides German or not; another non-English locale stays.
    if lang_de {
        crate::catalog::set_locale("de");
    } else if crate::catalog::german() {
        crate::catalog::set_locale("en");
    }
    let Some(d) = st.open else { return change };
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        st.open = None;
        return change;
    }
    let t = |de: &'static str, en: &'static str| crate::catalog::pick(de, en);
    let mut open = true;
    match d {
        Dialog::Shortcuts => {
            window(
                ctx,
                t("Tastenkürzel", "Keyboard Shortcuts"),
                egui::vec2(560.0, 440.0),
            )
            .open(&mut open)
            .show(ctx, |ui| shortcuts_ui(ui, st, shortcuts));
        }
        Dialog::Docs => {
            let size = help_center_size(ctx);
            window(
                ctx,
                &format!("{} - {}", info.name, t("Hilfecenter", "Help Center")),
                egui::vec2(760.0, 520.0),
            )
            .default_size(size)
            .open(&mut open)
            .show(ctx, |ui| {
                help_center_ui(ui, st, docs, skills, help_md, lang_de)
            });
        }
        Dialog::Licenses => {
            window(
                ctx,
                t("Lizenzen und Hinweise", "Licenses & Notices"),
                egui::vec2(640.0, 480.0),
            )
            .open(&mut open)
            .show(ctx, |ui| licenses_ui(ui, st, info));
        }
        Dialog::About => {
            window(
                ctx,
                &format!("{} {}", t("Über", "About"), info.name),
                egui::vec2(480.0, 300.0),
            )
            .open(&mut open)
            .show(ctx, |ui| about_ui(ui, info));
        }
        Dialog::Preferences => {
            window(
                ctx,
                t("Einstellungen", "Preferences"),
                egui::vec2(480.0, 220.0),
            )
            .open(&mut open)
            .show(ctx, |ui| {
                change = prefs_ui(ui, dark, zoom);
            });
        }
    }
    if !open {
        st.open = None;
    }
    change
}

fn shortcuts_ui(ui: &mut Ui, st: &mut HelpState, rows: &[ShortcutRow]) {
    let tk = theme::current(ui.ctx());
    ui.add(
        egui::TextEdit::singleline(&mut st.filter)
            .hint_text(crate::catalog::pick("Filtern...", "Filter..."))
            .desired_width(f32::INFINITY),
    );
    ui.add_space(6.0);
    let q = st.filter.to_lowercase();
    egui::ScrollArea::vertical().show(ui, |ui| {
        let mut group = "";
        egui::Grid::new("craft_shortcuts")
            .num_columns(2)
            .spacing([24.0, 6.0])
            .striped(true)
            .show(ui, |ui| {
                for (g, keys, what) in rows.iter().filter(|(g, k, w)| {
                    q.is_empty()
                        || g.to_lowercase().contains(&q)
                        || k.to_lowercase().contains(&q)
                        || w.to_lowercase().contains(&q)
                }) {
                    if g != group {
                        group = g;
                        ui.label(RichText::new(g).family(semibold()).color(tk.text_weak));
                        ui.end_row();
                    }
                    ui.label(RichText::new(keys).monospace().strong());
                    ui.label(what);
                    ui.end_row();
                }
            });
    });
}

fn help_center_ui(
    ui: &mut Ui,
    st: &mut HelpState,
    docs: &[Doc],
    skills: &[Doc],
    help_md: Option<&str>,
    de: bool,
) {
    let mut tabs = vec![
        (
            HelpTab::GetStarted,
            crate::catalog::pick("Erste Schritte", "Get Started"),
        ),
        (
            HelpTab::Functions,
            crate::catalog::pick("Funktionen", "Functions"),
        ),
        (
            HelpTab::Usage,
            crate::catalog::pick("Bedienung (GUI, CLI & MCP)", "Usage (GUI, CLI & MCP)"),
        ),
        (
            HelpTab::TipsTricks,
            crate::catalog::pick("Tipps & Tricks", "Tips & Tricks"),
        ),
        (
            HelpTab::PitfallsSafety,
            crate::catalog::pick("Häufige Fehler & Sicherheit", "Common Pitfalls & Safety"),
        ),
        (
            HelpTab::PlannedExtensions,
            crate::catalog::pick("Geplante Erweiterungen", "Planned Extensions"),
        ),
    ];
    if !skills.is_empty() {
        tabs.push((
            HelpTab::Skills,
            crate::catalog::pick("Mitgelieferte Skills", "Bundled Skills"),
        ));
    }
    tabs.push((
        HelpTab::OtherCrafts,
        crate::catalog::pick("Weitere Crafts", "Other Crafts"),
    ));
    tabs.push((
        HelpTab::Docs,
        crate::catalog::pick("Projektdateien & Doku", "Project Files & Docs"),
    ));

    // Tabs down the side, one per line, full labels (2B.2 rule 4).
    let mut current_label = String::new();
    egui::Panel::left("craft_help_tabs")
        .resizable(false)
        .exact_size(TAB_WIDTH)
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            for (tab, label) in &tabs {
                let b = egui::Button::selectable(
                    st.tab == *tab,
                    RichText::new(*label).size(BODY_SIZE - 0.5),
                )
                .min_size(egui::vec2(ui.available_width(), 32.0));
                if ui.add(b).clicked() {
                    st.tab = *tab;
                }
            }
        });
    if let Some((_, l)) = tabs.iter().find(|(t, _)| *t == st.tab) {
        current_label = (*l).to_string();
    }
    let sections = help_md.map(parse_help_md).unwrap_or_default();
    egui::CentralPanel::default().show(ui, |ui| {
        tab_content_ui(ui, st, sections, skills, docs, &current_label, de);
    });
}

/// The content of the open Help Center tab.
fn tab_content_ui(
    ui: &mut Ui,
    st: &mut HelpState,
    sections: HelpSections,
    skills: &[Doc],
    docs: &[Doc],
    label: &str,
    de: bool,
) {
    let body = match st.tab {
        HelpTab::GetStarted => Some(sections.get_started),
        HelpTab::Functions => Some(sections.functions),
        HelpTab::Usage => Some(sections.usage),
        HelpTab::TipsTricks => Some(sections.tips_tricks),
        HelpTab::PitfallsSafety => Some(sections.pitfalls_safety),
        HelpTab::PlannedExtensions => Some(sections.planned_extensions),
        HelpTab::OtherCrafts => Some(sections.other_crafts),
        HelpTab::Skills | HelpTab::Docs => None,
    };
    match (st.tab, body) {
        (_, Some(body)) => section_ui(ui, &mut st.md, label, &body, de),
        (HelpTab::Skills, None) => {
            doc_list_ui(ui, &mut st.skill, &mut st.md, skills, "craft_skills_list")
        }
        (_, None) => doc_list_ui(ui, &mut st.doc, &mut st.md, docs, "craft_docs_list"),
    }
}

/// Body text a little larger than the app's, and room between blocks (2B.2 rules 2 and 6).
/// Zoom still applies: these are egui points.
fn reading_style(ui: &mut Ui) {
    let style = ui.style_mut();
    if let Some(f) = style.text_styles.get_mut(&egui::TextStyle::Body) {
        f.size = f.size.max(BODY_SIZE);
    }
    if let Some(f) = style.text_styles.get_mut(&egui::TextStyle::Monospace) {
        f.size = f.size.max(BODY_SIZE - 1.5);
    }
    style.spacing.item_spacing.y = style.spacing.item_spacing.y.max(8.0);
}

/// Markdown in a scrolling reading column of about 72 characters (2B.2 rules 1 and 3).
fn markdown_pane(ui: &mut Ui, cache: &mut MarkdownCache, salt: (&str, &str), text: &str) {
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            reading_style(ui);
            crate::markdown::show(ui, cache, text, READING_WIDTH);
        });
}

/// A `HELP.md` section without its own `## ` heading line (the tab title shows it).
fn without_heading(body: &str) -> &str {
    match body.split_once('\n') {
        Some((first, rest)) if first.starts_with("## ") => rest.trim_start_matches('\n'),
        _ => body,
    }
}

/// Title row with a Copy button on the right.
fn title_row(ui: &mut Ui, title: &str, copy: Option<&str>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).family(semibold()).size(20.0));
        if let Some(text) = copy {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(crate::catalog::pick("Kopieren", "Copy"))
                    .clicked()
                {
                    ui.ctx().copy_text(text.to_string());
                }
            });
        }
    });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
}

/// One Help Center section from `HELP.md`; a missing section says so (2B.1, no filler).
fn section_ui(ui: &mut Ui, cache: &mut MarkdownCache, title: &str, body: &str, de: bool) {
    let text = without_heading(body).trim();
    if text.is_empty() {
        title_row(ui, title, None);
        let warn = theme::tone_colors(crate::Tone::Warn, ui.visuals().dark_mode).0;
        ui.label(
            RichText::new(if de {
                format!("Die HELP.md dieser App hat noch keinen Abschnitt \u{201e}{title}\u{201c}.")
            } else {
                crate::catalog::trf(
                    "This app's HELP.md has no {title} section yet.",
                    &[("title", &title)],
                )
            })
            .color(warn)
            .size(BODY_SIZE),
        );
        return;
    }
    title_row(ui, title, Some(text));
    markdown_pane(ui, cache, ("craft_help_sec", title), text);
}

/// Markdown files are rendered; anything else is shown as plain monospace text.
fn is_markdown(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

fn doc_list_ui(
    ui: &mut Ui,
    selected: &mut Option<(String, Result<String, String>)>,
    cache: &mut MarkdownCache,
    docs: &[Doc],
    salt: &str,
) {
    if selected.is_none() {
        if let Some(first) = docs.iter().find(|d| d.available()) {
            *selected = Some((first.title.clone(), first.load()));
        }
    }
    if docs.is_empty() && selected.is_none() {
        ui.label(crate::catalog::pick(
            "Keine Dokumente vorhanden.",
            "This app lists no documents.",
        ));
        return;
    }
    egui::Panel::left(salt)
        .resizable(true)
        .default_size(220.0)
        .show(ui, |ui| {
            ui.add_space(4.0);
            for d in docs {
                let sel = selected.as_ref().is_some_and(|(t, _)| *t == d.title);
                let ok = d.available();
                let r = ui
                    .add_enabled(
                        ok,
                        egui::Button::selectable(sel, d.title.as_str())
                            .min_size(egui::vec2(ui.available_width(), 28.0)),
                    )
                    .on_hover_text(d.path.display().to_string());
                let r = if ok {
                    r
                } else {
                    r.on_disabled_hover_text(format!(
                        "{} {}",
                        crate::catalog::pick("nicht gefunden:", "not found:"),
                        d.path.display()
                    ))
                };
                if r.clicked() {
                    *selected = Some((d.title.clone(), d.load()));
                }
            }
        });
    egui::CentralPanel::default().show(ui, |ui| match selected {
        None => {
            ui.label(crate::catalog::pick(
                "Links ein Dokument w\u{e4}hlen.",
                "Choose a document on the left.",
            ));
        }
        Some((title, Ok(text))) => {
            title_row(ui, title.as_str(), Some(text.as_str()));
            let md = docs
                .iter()
                .find(|d| d.title == *title)
                .is_none_or(|d| is_markdown(&d.path));
            if md {
                markdown_pane(ui, cache, ("craft_doc_text", salt), text.as_str());
            } else {
                egui::ScrollArea::both()
                    .id_salt(("craft_doc_plain", salt))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(text.as_str()).monospace())
                                .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
            }
        }
        Some((_, Err(e))) => {
            ui.colored_label(
                theme::tone_colors(crate::Tone::Danger, ui.visuals().dark_mode).0,
                e.as_str(),
            );
        }
    });
}

fn licenses_ui(ui: &mut Ui, st: &mut HelpState, info: &AppInfo) {
    ui.label(
        RichText::new(format!(
            "{} {} - {}",
            info.name,
            info.version,
            if info.license.is_empty() {
                "MIT OR Apache-2.0"
            } else {
                &info.license
            }
        ))
        .family(semibold()),
    );
    ui.label(crate::catalog::pick("Sie dürfen die Software unter der MIT-Lizenz oder der Apache-Lizenz 2.0 verwenden, nach Ihrer Wahl. Ohne Gewährleistung.", "You may use this software under the MIT license or the Apache License 2.0, at your option. Provided without warranty."));
    if !info.safety.is_empty() {
        ui.add_space(4.0);
        ui.label(&info.safety);
    }
    ui.add_space(8.0);
    ui.label(
        RichText::new(format!(
            "{} ({})",
            crate::catalog::pick("Fremdkomponenten", "Third-party components"),
            info.third_party.len()
        ))
        .family(semibold()),
    );
    ui.add(
        egui::TextEdit::singleline(&mut st.filter)
            .hint_text(crate::catalog::pick("Filtern...", "Filter..."))
            .desired_width(f32::INFINITY),
    );
    let q = st.filter.to_lowercase();
    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new("craft_licenses")
            .num_columns(3)
            .striped(true)
            .spacing([18.0, 4.0])
            .show(ui, |ui| {
                for (name, ver, lic) in info.third_party.iter().filter(|(n, _, l)| {
                    q.is_empty() || n.to_lowercase().contains(&q) || l.to_lowercase().contains(&q)
                }) {
                    ui.label(RichText::new(name).monospace());
                    ui.label(RichText::new(ver).monospace());
                    ui.label(lic);
                    ui.end_row();
                }
            });
        if info.third_party.is_empty() {
            ui.label(crate::catalog::pick(
                "Liste beim Build nicht erzeugt.",
                "List was not generated at build time.",
            ));
        }
    });
}

fn about_ui(ui: &mut Ui, info: &AppInfo) {
    ui.vertical_centered(|ui| {
        ui.add_space(6.0);
        ui.label(RichText::new(&info.name).family(theme::bold()).size(26.0));
        ui.label(
            RichText::new(crate::catalog::trf(
                "Version {version}",
                &[("version", &info.version)],
            ))
            .size(15.0),
        );
        ui.add_space(4.0);
        if !info.description.is_empty() {
            ui.label(&info.description);
        }
    });
    ui.add_space(10.0);
    egui::Grid::new("craft_about")
        .num_columns(2)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            let rows = [
                (crate::catalog::pick("Build", "Built"), info.built.as_str()),
                ("Commit", info.commit.as_str()),
                (
                    crate::catalog::pick("Lizenz", "License"),
                    info.license.as_str(),
                ),
                (
                    crate::catalog::pick("Quelle", "Source"),
                    info.repository.as_str(),
                ),
            ];
            for (k, v) in rows {
                if v.is_empty() {
                    continue;
                }
                ui.label(RichText::new(k).family(semibold()));
                ui.label(RichText::new(v).monospace());
                ui.end_row();
            }
        });
    if !info.safety.is_empty() {
        ui.add_space(8.0);
        ui.label(&info.safety);
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if !info.repository.is_empty()
            && ui
                .button(crate::catalog::pick("Quelle kopieren", "Copy source link"))
                .clicked()
        {
            ui.ctx().copy_text(info.repository.clone());
        }
        if ui
            .button(crate::catalog::pick(
                "Versionsinfo kopieren",
                "Copy version info",
            ))
            .clicked()
        {
            ui.ctx().copy_text(format!(
                "{} {} ({} {})",
                info.name, info.version, info.commit, info.built
            ));
        }
    });
}

fn prefs_ui(ui: &mut Ui, dark: bool, zoom: f32) -> PrefsChange {
    let mut c = PrefsChange::default();
    egui::Grid::new("craft_prefs")
        .num_columns(2)
        .spacing([16.0, 10.0])
        .show(ui, |ui| {
            ui.label(crate::catalog::pick("Farbschema", "Theme"));
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(!dark, crate::catalog::pick("Hell", "Light"))
                    .clicked()
                {
                    c.dark = Some(false);
                }
                if ui
                    .selectable_label(dark, crate::catalog::pick("Dunkel", "Dark"))
                    .clicked()
                {
                    c.dark = Some(true);
                }
            });
            ui.end_row();
            ui.label(crate::catalog::pick("Sprache", "Language"));
            ui.horizontal_wrapped(|ui| {
                let current = crate::catalog::locale();
                for code in crate::catalog::offered() {
                    let name = crate::catalog::display_name(code);
                    if ui.selectable_label(current == code, name).clicked() {
                        c.lang = Some(code);
                        match code {
                            "de" => c.lang_en = Some(false),
                            "en" => c.lang_en = Some(true),
                            _ => {}
                        }
                    }
                }
            });
            ui.end_row();
            ui.label("Zoom");
            let mut z = zoom;
            if ui
                .add(
                    egui::Slider::new(&mut z, crate::shell::ZOOM_MIN..=crate::shell::ZOOM_MAX)
                        .step_by(0.05)
                        .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                )
                .changed()
            {
                c.zoom = Some(z);
            }
            ui.end_row();
        });
    ui.add_space(6.0);
    ui.label(
        RichText::new(crate::catalog::pick(
            "Wird in ui.json neben der Datenbank gespeichert.",
            "Saved in ui.json next to the database.",
        ))
        .color(theme::current(ui.ctx()).text_weak),
    );
    c
}

/// Help suite checks for CRAFT_MENU_BAR_STANDARD 2B.1 and 2B.2.
#[cfg(test)]
mod help_suite_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;

    #[test]
    fn embedded_help_md_from_docs_feeds_the_help_center() {
        let docs = vec![
            Doc::embedded("README.md", PathBuf::from("README.md"), "# Readme"),
            Doc::embedded(
                "Help",
                PathBuf::from("C:/repo/HELP.md"),
                "# Help\n\n## Get Started\n",
            ),
        ];
        assert_eq!(embedded_help(&docs), Some("# Help\n\n## Get Started\n"));
        let not_embedded = vec![Doc::file("HELP.md", PathBuf::from("HELP.md"))];
        assert_eq!(embedded_help(&not_embedded), None);
        assert_eq!(embedded_help(&[]), None);
    }

    const FULL: &str = "# Demo help\n\n\
## Get Started\n\n### First steps\n\nRun the app in **demo** mode.\n\n\
## Functions\n\nThings it does.\n\n\
## Usage (GUI, CLI & MCP)\n\nUse it.\n\n\
## Tips & Tricks\n\nTips.\n\n\
## Common Pitfalls & Safety\n\nCare.\n\n\
## Planned Extensions\n\nNothing planned right now (as of 2026-12-12).\n\n\
## Other Crafts\n\n| Craft | Flow |\n|---|---|\n| WikiCraft | notes |\n";

    fn harness(md: &str, tab: HelpTab, size: [f32; 2]) -> Harness<'static, HelpState> {
        let md = md.to_string();
        let mut st = HelpState::default();
        st.open_tab(tab);
        let info = AppInfo {
            name: "Demo".into(),
            version: "1.0.0".into(),
            ..Default::default()
        };
        let mut fonts_ready = false;
        Harness::builder().with_size(size).build_ui_state(
            move |ui, st: &mut HelpState| {
                let ctx = ui.ctx().clone();
                if !fonts_ready {
                    theme::install_fonts(&ctx);
                    theme::apply(&ctx, false);
                    fonts_ready = true;
                    return;
                }
                show_center(&ctx, st, &info, &[], &[], &[], Some(&md), false, false, 1.0);
            },
            st,
        )
    }

    fn settled(mut h: Harness<'static, HelpState>) -> Harness<'static, HelpState> {
        h.run_steps(6);
        h
    }

    #[test]
    fn help_text_is_rendered_markdown_not_raw() {
        let h = settled(harness(FULL, HelpTab::GetStarted, [1300.0, 900.0]));
        assert!(
            h.query_by_label_contains("###").is_none(),
            "a heading marker is shown raw"
        );
        assert!(
            h.query_by_label_contains("**").is_none(),
            "an emphasis marker is shown raw"
        );
        assert!(h.query_by_label_contains("First steps").is_some());
    }

    #[test]
    fn help_center_tabs_are_a_list_down_the_side() {
        let h = settled(harness(FULL, HelpTab::GetStarted, [1300.0, 900.0]));
        let rects: Vec<egui::Rect> = [
            "Functions",
            "Tips & Tricks",
            "Common Pitfalls & Safety",
            "Planned Extensions",
        ]
        .iter()
        .map(|l| h.get_by_label(l).rect())
        .collect();
        for w in rects.windows(2) {
            assert!(
                (w[0].left() - w[1].left()).abs() < 2.0,
                "tabs not in one column: {rects:?}"
            );
            assert!(
                w[1].top() > w[0].bottom() - 1.0,
                "tabs not stacked: {rects:?}"
            );
        }
    }

    #[test]
    fn help_center_opens_large_and_fits_a_small_window() {
        let h = settled(harness(FULL, HelpTab::GetStarted, [1300.0, 900.0]));
        let r = h
            .ctx
            .memory(|m| m.area_rect(window_id("Demo - Help Center")))
            .expect("help center window");
        assert!(r.width() >= 900.0, "too narrow at 1300 px: {r:?}");
        assert!(r.height() >= 600.0, "too short at 900 px: {r:?}");

        let h = settled(harness(FULL, HelpTab::GetStarted, [800.0, 600.0]));
        let r = h
            .ctx
            .memory(|m| m.area_rect(window_id("Demo - Help Center")))
            .expect("help center window");
        assert!(
            r.width() <= 800.0 && r.height() <= 600.0,
            "does not fit: {r:?}"
        );
    }

    #[test]
    fn the_title_uses_a_plain_hyphen() {
        let h = settled(harness(FULL, HelpTab::GetStarted, [1300.0, 900.0]));
        assert!(h.query_by_label("Demo - Help Center").is_some());
    }

    #[test]
    fn a_missing_section_says_so_instead_of_filler() {
        let md = "## Get Started\n\n1. Open it.\n";
        let h = settled(harness(md, HelpTab::TipsTricks, [1300.0, 900.0]));
        assert!(
            h.query_by_label_contains("has no Tips & Tricks section")
                .is_some(),
            "missing section not reported"
        );
    }

    #[test]
    fn a_later_heading_for_a_filled_tab_does_not_replace_it() {
        // Older guides keep an intro such as "## What Is X?" below the standard
        // sections; it must not overwrite the real Get Started.
        let md = "## Get Started\n\n1. Open it.\n\n## Reference\n\nOld notes.\n\n\
                  ## What Is Demo?\n\nAn intro.\n";
        let s = parse_help_md(md);
        assert!(s.get_started.contains("1. Open it."), "{}", s.get_started);
        assert!(!s.get_started.contains("An intro."), "{}", s.get_started);
    }

    #[test]
    fn what_inside_a_heading_does_not_make_it_get_started() {
        // "## 2. Functions (what each part does)" is the Functions section.
        let md = "## 1. Get Started (5 steps)\n\n1. Open it.\n\n\
                  ## 2. Functions (what each part does)\n\n- Draws.\n\n\
                  ## 3. What is this?\n\nAn intro.\n";
        let s = parse_help_md(md);
        assert!(
            s.functions.contains("- Draws."),
            "functions: {}",
            s.functions
        );
        assert!(s.get_started.contains("1. Open it."), "{}", s.get_started);
    }

    #[test]
    fn a_get_started_heading_beats_an_earlier_what_is_intro() {
        // CelCraft and TravelCraft open with "## 1. What X Is & Does", then
        // "## 2. Get Started (5-Step First-Run Tour)". The steps belong in the tab.
        let md = "## 1. What Demo Is & Does\n\nAn intro.\n\n\
                  ## 2. Get Started (5-Step First-Run Tour)\n\n1. Open it.\n";
        let s = parse_help_md(md);
        assert!(s.get_started.contains("1. Open it."), "{}", s.get_started);
        // Without a Get Started heading the intro still fills the tab.
        let s = parse_help_md("## What is Demo?\n\nAn intro.\n");
        assert!(s.get_started.contains("An intro."), "{}", s.get_started);
    }

    /// Review pictures of the Help Center (2B.3). Needs a GPU, so it is opt-in:
    /// `cargo test -p craft-biz-ui --lib help_screenshots -- --ignored`; PNGs land in
    /// `target/help-screenshots/`. With `CRAFT_HELP_MD` set to an app's `HELP.md`, it draws
    /// every tab of that file instead (for reviewing an app's help text).
    #[test]
    #[ignore]
    fn help_screenshots() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/help-screenshots");
        std::fs::create_dir_all(&dir).unwrap();
        if let Ok(path) = std::env::var("CRAFT_HELP_MD") {
            let md = std::fs::read_to_string(&path).unwrap();
            let tabs = [
                HelpTab::GetStarted,
                HelpTab::Functions,
                HelpTab::Usage,
                HelpTab::TipsTricks,
                HelpTab::PitfallsSafety,
                HelpTab::PlannedExtensions,
                HelpTab::OtherCrafts,
            ];
            for (i, tab) in tabs.into_iter().enumerate() {
                let mut h = settled(harness(&md, tab, [1280.0, 800.0]));
                h.run_steps(2);
                let img = h.render().unwrap();
                img.save(dir.join(format!("app-tab-{}.png", i + 1)))
                    .unwrap();
            }
            return;
        }
        for (name, tab, size) in [
            ("get-started-1280x800", HelpTab::GetStarted, [1280.0, 800.0]),
            (
                "other-crafts-1920x1080",
                HelpTab::OtherCrafts,
                [1920.0, 1080.0],
            ),
            (
                "missing-section-1280x800",
                HelpTab::TipsTricks,
                [1280.0, 800.0],
            ),
        ] {
            let md = if name.starts_with("missing") {
                "## Get Started\n\nHi.\n"
            } else {
                FULL
            };
            let mut h = settled(harness(md, tab, size));
            h.run_steps(2);
            let img = h.render().unwrap();
            img.save(dir.join(format!("{name}.png"))).unwrap();
        }
    }

    #[test]
    fn missing_sections_lists_what_help_md_lacks() {
        assert!(missing_sections(FULL).is_empty());
        let gaps = missing_sections("## Get Started\n\nHi.\n\n## Functions\n\nF.\n");
        assert_eq!(
            gaps,
            vec![
                "Usage (GUI, CLI & MCP)",
                "Tips & Tricks",
                "Common Pitfalls & Safety",
                "Planned Extensions",
                "Other Crafts"
            ]
        );
    }
}
