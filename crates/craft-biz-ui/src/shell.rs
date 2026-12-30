//! App frame shared by every suite window: settings, wheel zoom, toasts,
//! top bar, navigation rail, status bar, screenshots.

use crate::a11y::AutomationId;
use crate::skins::{SkinId, SkinState};
use crate::theme::{self, semibold, Tone};
use crate::widgets;
use egui::{Context, CornerRadius, FontFamily, Key, Modifiers, RichText, Sense, Stroke, Ui};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const ZOOM_MIN: f32 = 0.5;
pub const ZOOM_MAX: f32 = 3.0;

/// Per-user window settings, stored as JSON next to the app's database.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub dark: bool,
    pub zoom: f32,
    pub lang: String,
    /// Which panels are shown (Window menu).
    pub layout: Layout,
    /// Recently opened databases, newest first (File > Open Recent).
    pub recent: Vec<String>,
    /// Skin from View > Interface Theme (a [`SkinId`] name such as `"BattleConsole"`).
    /// None: the plain suite theme, dark or light per `dark`.
    pub skin: Option<String>,
    /// Navigation-rail group captions that are currently collapsed.
    pub nav_collapsed: Vec<String>,
    /// False until the rail has applied the first-run collapse: every group
    /// shut except the one that holds the current view.
    pub nav_collapse_ready: bool,
    /// Let external AI agents connect to this open window over the authenticated
    /// loopback control channel (off by default).
    pub allow_agent_control: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        UiSettings {
            dark: false,
            zoom: 1.0,
            lang: "de".into(),
            layout: Layout::default(),
            recent: Vec::new(),
            skin: None,
            nav_collapsed: Vec::new(),
            nav_collapse_ready: false,
            allow_agent_control: false,
        }
    }
}

impl UiSettings {
    pub fn nav_group_collapsed(&self, name: &str) -> bool {
        self.nav_collapsed.iter().any(|g| g == name)
    }

    pub fn toggle_nav_group(&mut self, name: &str) {
        if let Some(i) = self.nav_collapsed.iter().position(|g| g == name) {
            self.nav_collapsed.remove(i);
        } else {
            self.nav_collapsed.push(name.to_string());
        }
    }

    pub fn expand_nav_group(&mut self, name: &str) {
        self.nav_collapsed.retain(|g| g != name);
    }

    /// First-run rail: collapse every group except `keep`.
    pub fn collapse_nav_groups_except(&mut self, groups: &[String], keep: Option<&str>) {
        self.nav_collapsed = groups
            .iter()
            .filter(|g| keep != Some(g.as_str()))
            .cloned()
            .collect();
        self.nav_collapse_ready = true;
    }
}

/// Panel visibility, toggled from the Window menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub nav: bool,
    pub detail: bool,
    pub status: bool,
    pub quick: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            nav: true,
            detail: true,
            status: true,
            quick: false,
        }
    }
}

/// How the views are reached: the left rail, the top button row, or neither
/// (palette and menus still switch views). Exactly one mode is active; the
/// View menu offers these three instead of repeating every page entry that
/// the rail and the row already show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavMode {
    Sidebar,
    ButtonBar,
    None,
}

impl NavMode {
    /// The active mode, or `None` when rail and row are both on or off in a
    /// combination no mode describes (e.g. a settings file from before the
    /// trio existed). Picking any mode normalises the flags.
    pub fn of(layout: &Layout) -> Option<Self> {
        match (layout.nav, layout.quick) {
            (true, false) => Some(NavMode::Sidebar),
            (false, true) => Some(NavMode::ButtonBar),
            (false, false) => Some(NavMode::None),
            (true, true) => None,
        }
    }

    pub fn apply(self, layout: &mut Layout) {
        match self {
            NavMode::Sidebar => {
                layout.nav = true;
                layout.quick = false;
            }
            NavMode::ButtonBar => {
                layout.nav = false;
                layout.quick = true;
            }
            NavMode::None => {
                layout.nav = false;
                layout.quick = false;
            }
        }
    }
}

pub const RECENT_MAX: usize = 8;

impl UiSettings {
    /// Put `path` first in the recent list (no duplicates, at most [`RECENT_MAX`]).
    pub fn push_recent(&mut self, path: &Path) {
        let p = path.display().to_string();
        self.recent.retain(|r| !r.eq_ignore_ascii_case(&p));
        self.recent.insert(0, p);
        self.recent.truncate(RECENT_MAX);
    }
}

impl UiSettings {
    pub fn load(path: &Path) -> UiSettings {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .map(UiSettings::sanitized)
            .unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    }
    fn sanitized(mut self) -> UiSettings {
        if !self.zoom.is_finite() {
            self.zoom = 1.0;
        }
        self.zoom = self.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        self
    }
}

/// Settings file for an app: `<dir of db>/ui.json`.
pub fn settings_path(db: &Path) -> PathBuf {
    db.parent()
        .map(|p| p.join("ui.json"))
        .unwrap_or_else(|| PathBuf::from("ui.json"))
}

/// One-time setup: fonts, theme, zoom. May run before the first frame: the saved zoom is
/// applied by the next [`handle_zoom`], because before the window has a size egui would
/// scale its 10000 point placeholder and lay the first frame out far too big (BUG-149).
pub fn install(ctx: &Context, s: &UiSettings) {
    theme::install_fonts(ctx);
    apply_look(ctx, s);
    ctx.data_mut(|d| d.insert_temp(zoom_pending_id(), true));
    ctx.options_mut(|o| o.zoom_with_keyboard = true);
}

fn zoom_pending_id() -> egui::Id {
    egui::Id::unique("craft-biz-ui.zoom-pending")
}

/// Ctrl+mouse wheel (and pinch) zoom, Ctrl+0 reset. Ctrl+Plus/Minus are handled
/// by egui itself. Returns the new zoom when it changed this frame. The first call after
/// [`install`] applies the saved zoom.
pub fn handle_zoom(ctx: &Context, s: &mut UiSettings) -> Option<f32> {
    if ctx
        .data_mut(|d| d.remove_temp::<bool>(zoom_pending_id()))
        .is_some()
    {
        ctx.set_zoom_factor(s.zoom);
        return None;
    }
    let delta = ctx.input(|i| i.zoom_delta());
    let reset = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Num0));
    let current = ctx.zoom_factor();
    let target = if reset {
        1.0
    } else if (delta - 1.0).abs() > f32::EPSILON {
        (current * delta).clamp(ZOOM_MIN, ZOOM_MAX)
    } else {
        current
    };
    if (target - current).abs() > 1e-4 {
        ctx.set_zoom_factor(target);
    }
    if (target - s.zoom).abs() > 1e-4 {
        s.zoom = target;
        Some(target)
    } else {
        None
    }
}

/// Toggle dark mode and re-apply the theme.
/// Light or dark, as the status bar toggle and the Preferences dialog ask for it.
/// With a skin, the skin's own partner is chosen (a dark skin goes to its light
/// partner and back), so the toggle never silently drops the user's skin.
pub fn set_dark(ctx: &Context, s: &mut UiSettings, dark: bool) {
    if let Some(skin) = s.skin.as_deref().and_then(skin_by_name) {
        if skin.is_light() == dark {
            let next = if dark {
                dark_partner(skin)
            } else {
                skin.light_partner()
            };
            s.skin = Some(format!("{next:?}"));
        }
    }
    s.dark = dark;
    apply_look(ctx, s);
}

/// A skin by its [`SkinId`] name, e.g. `"DaylightStudio"`.
pub fn skin_by_name(name: &str) -> Option<SkinId> {
    SkinId::ALL
        .iter()
        .copied()
        .find(|k| format!("{k:?}") == name)
}

fn dark_partner(light: SkinId) -> SkinId {
    SkinId::ALL
        .iter()
        .copied()
        .find(|k| !k.is_light() && k.light_partner() == light)
        .unwrap_or(SkinId::BattleConsole)
}

/// Paint the window in the chosen look: the skin's palette and tokens, or the
/// plain suite theme when no skin is set.
pub fn apply_look(ctx: &Context, s: &UiSettings) {
    match s.skin.as_deref().and_then(skin_by_name) {
        Some(skin) => {
            theme::apply(ctx, !skin.is_light());
            let state = SkinState {
                skin,
                decor: skin.recommended_decor(),
                last_dark: skin,
                backdrop: skin.recommended_backdrop(),
                app: String::new(),
                ..SkinState::default()
            };
            state.apply_to_ctx(ctx);
            theme::set_tokens(ctx, state.palette().tokens());
        }
        None => {
            theme::clear_tokens(ctx);
            theme::apply(ctx, s.dark);
        }
    }
}

/// View > Interface Theme > a skin. False when `name` is no skin.
pub fn select_skin(ctx: &Context, s: &mut UiSettings, name: &str) -> bool {
    let Some(skin) = skin_by_name(name) else {
        return false;
    };
    s.skin = Some(format!("{skin:?}"));
    s.dark = !skin.is_light();
    apply_look(ctx, s);
    true
}

/// View > Interface Theme > Standard Dark / Standard Light: no skin.
pub fn use_standard(ctx: &Context, s: &mut UiSettings, dark: bool) {
    s.skin = None;
    s.dark = dark;
    apply_look(ctx, s);
}

/// Entries of View > Interface Theme when the app brings none of its own:
/// the plain suite theme (dark, light), then every skin. The current one is checked.
pub fn theme_items(s: &UiSettings, de: bool) -> Vec<crate::menu::Item> {
    use crate::menu::Item;
    let t = |d: &str, e: &str| {
        if de {
            d.to_string()
        } else {
            crate::catalog::pick_string(d, e)
        }
    };
    let current = s.skin.as_deref().and_then(skin_by_name);
    let mut items = vec![
        Item::action(t("Standard dunkel", "Standard Dark"), "shell.theme_dark")
            .checked(current.is_none() && s.dark),
        Item::action(t("Standard hell", "Standard Light"), "shell.theme_light")
            .checked(current.is_none() && !s.dark),
        Item::sep(),
    ];
    items.extend(SkinId::ALL.iter().map(|&k| {
        Item::action(k.label(), &format!("shell.skin.{k:?}")).checked(current == Some(k))
    }));
    items
}

struct Toast {
    text: String,
    tone: Tone,
    born: Instant,
}

/// Short messages in the bottom-right corner. Errors stay longer.
#[derive(Default)]
pub struct Toasts {
    items: Vec<Toast>,
}

impl Toasts {
    pub fn push(&mut self, text: impl Into<String>, tone: Tone) {
        self.items.push(Toast {
            text: text.into(),
            tone,
            born: Instant::now(),
        });
        if self.items.len() > 5 {
            self.items.remove(0);
        }
    }
    pub fn ok(&mut self, text: impl Into<String>) {
        self.push(text, Tone::Ok)
    }
    pub fn err(&mut self, text: impl Into<String>) {
        self.push(text, Tone::Danger)
    }
    pub fn latest(&self) -> Option<(&str, Tone)> {
        self.items.last().map(|t| (t.text.as_str(), t.tone))
    }
    pub fn show(&mut self, ctx: &Context) {
        self.items.retain(|t| {
            t.born.elapsed()
                < if t.tone == Tone::Danger {
                    Duration::from_secs(9)
                } else {
                    Duration::from_secs(4)
                }
        });
        if self.items.is_empty() {
            return;
        }
        let dark = ctx.global_style().visuals.dark_mode;
        let mut close = None;
        egui::Area::new(egui::Id::unique("craft_toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for (i, t) in self.items.iter().enumerate() {
                    let (fg, bg) = theme::tone_colors(t.tone, dark);
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(1.0, theme::tone_solid(t.tone, dark)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .shadow(egui::epaint::Shadow {
                            offset: [0, 4],
                            blur: 12,
                            spread: 0,
                            color: theme::tokens(dark).shadow,
                        })
                        .show(ui, |ui| {
                            ui.set_max_width(420.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&t.text).color(fg).family(semibold()));
                                if ui
                                    .small_button("x")
                                    .on_hover_text(crate::catalog::tr("close"))
                                    .clicked()
                                {
                                    close = Some(i);
                                }
                            });
                        });
                    ui.add_space(6.0);
                }
            });
        if let Some(i) = close {
            self.items.remove(i);
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

/// Top bar: app mark + title, then `middle` (search, palette hint), then `right`.
pub fn top_bar(
    ui: &mut Ui,
    app: &str,
    tone: Tone,
    middle: impl FnOnce(&mut Ui),
    right: impl FnOnce(&mut Ui),
) {
    let t = theme::current(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(40.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), theme::tone_solid(tone, t.dark));
        let mark: String = app
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default();
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            mark,
            egui::FontId::new(16.0, theme::bold()),
            if t.dark {
                t.canvas
            } else {
                egui::Color32::WHITE
            },
        );
        ui.label(RichText::new(app).family(theme::bold()).size(18.0));
        ui.add_space(16.0);
        middle(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
}

/// Item in the left navigation rail.
pub fn nav_item(
    ui: &mut Ui,
    icon: &str,
    label: &str,
    selected: bool,
    badge: Option<(usize, Tone)>,
) -> egui::Response {
    let t = theme::current(ui.ctx());
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, label));
    let mut truncated = false;
    if ui.is_rect_visible(rect) {
        let bg = if selected {
            Some(t.accent_soft)
        } else if resp.hovered() {
            Some(t.sunken)
        } else {
            None
        };
        if let Some(bg) = bg {
            ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
        }
        if selected {
            let bar = egui::Rect::from_min_size(
                rect.left_top() + egui::vec2(0.0, 6.0),
                egui::vec2(3.0, rect.height() - 12.0),
            );
            ui.painter()
                .rect_filled(bar, CornerRadius::same(2), t.accent);
        }
        let fg = if selected && !t.dark {
            theme::tone_colors(Tone::Accent, false).0
        } else {
            t.text
        };
        ui.painter().text(
            rect.left_center() + egui::vec2(14.0, 0.0),
            egui::Align2::LEFT_CENTER,
            icon,
            egui::FontId::proportional(16.0),
            fg,
        );
        let fam = if selected {
            semibold()
        } else {
            FontFamily::Proportional
        };
        let badge_w = badge
            .filter(|(n, _)| *n > 0)
            .map(|(n, _)| {
                widgets::pill_size(
                    ui.painter(),
                    &if n > 99 {
                        "99+".to_string()
                    } else {
                        n.to_string()
                    },
                )
                .x + 12.0
            })
            .unwrap_or(0.0);
        let mut job = egui::text::LayoutJob::simple_singleline(
            label.to_string(),
            egui::FontId::new(14.5, fam),
            fg,
        );
        job.wrap =
            egui::text::TextWrapping::truncate_at_width((rect.width() - 48.0 - badge_w).max(30.0));
        let galley = ui.painter().layout_job(job);
        let pos = rect.left_center() + egui::vec2(40.0, -galley.size().y / 2.0);
        truncated = galley.elided;
        ui.painter().galley(pos, galley, fg);
        if let Some((n, tone)) = badge.filter(|(n, _)| *n > 0) {
            let s = if n > 99 {
                "99+".to_string()
            } else {
                n.to_string()
            };
            let size = widgets::pill_size(ui.painter(), &s);
            widgets::paint_pill(
                ui.painter(),
                egui::pos2(rect.right() - size.x - 8.0, rect.center().y - size.y / 2.0),
                &s,
                tone,
                t.dark,
            );
        }
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if truncated {
        resp.on_hover_text(label)
    } else {
        resp
    }
}

/// Group caption in the navigation rail.
pub fn nav_caption(ui: &mut Ui, text: &str) {
    let t = theme::current(ui.ctx());
    ui.add_space(10.0);
    ui.label(
        RichText::new(text.to_uppercase())
            .size(11.5)
            .family(semibold())
            .color(t.text_weak),
    );
    ui.add_space(2.0);
}

/// Clickable group header in the navigation rail. Returns the click response.
pub fn nav_group_header(ui: &mut Ui, text: &str, collapsed: bool) -> egui::Response {
    let t = theme::current(ui.ctx());
    ui.add_space(8.0);
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 22.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(5), t.sunken);
        }
        let mark = if collapsed { "\u{25B6}" } else { "\u{25BC}" };
        ui.painter().text(
            rect.left_center() + egui::vec2(4.0, 0.0),
            egui::Align2::LEFT_CENTER,
            mark,
            egui::FontId::proportional(12.0),
            t.text_weak,
        );
        ui.painter().text(
            rect.left_center() + egui::vec2(18.0, 0.0),
            egui::Align2::LEFT_CENTER,
            text.to_uppercase(),
            egui::FontId::new(11.5, semibold()),
            t.text_weak,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Status bar: last message left, zoom / theme / version right. Returns true when the theme button was clicked.
pub fn status_bar(
    ui: &mut Ui,
    message: Option<(&str, Tone)>,
    zoom: f32,
    dark: bool,
    right_info: &str,
) -> StatusClick {
    let t = theme::current(ui.ctx());
    let mut out = StatusClick::default();
    ui.horizontal(|ui| {
        match message {
            Some((m, tone)) => {
                ui.label(RichText::new(m).color(theme::tone_colors(tone, t.dark).0));
            }
            None => {
                ui.label(RichText::new(crate::catalog::tr("Ready")).color(t.text_weak));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(right_info)
                    .family(FontFamily::Monospace)
                    .size(12.0)
                    .color(t.text_weak),
            );
            ui.separator();
            if ui
                .button(if dark { "Light" } else { "Dark" })
                .on_hover_text(crate::catalog::tr("Switch light / dark"))
                .automation_id("shell.theme_toggle")
                .clicked()
            {
                out.toggle_theme = true;
            }
            if ui
                .button(format!("{:.0}%", zoom * 100.0))
                .on_hover_text(crate::catalog::tr(
                    "Zoom: Ctrl + mouse wheel, Ctrl +/-; click to reset",
                ))
                .automation_id("shell.zoom_reset")
                .clicked()
            {
                out.reset_zoom = true;
            }
        });
    });
    out
}

#[derive(Debug, Default, Clone, Copy)]
pub struct StatusClick {
    pub toggle_theme: bool,
    pub reset_zoom: bool,
}

/// Render N frames, save one PNG, close the window. For docs and review snapshots.
pub struct Shot {
    pub path: PathBuf,
    requested: bool,
    frames: u32,
    slot: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
}

impl Shot {
    pub fn new(path: PathBuf) -> Shot {
        Shot {
            path,
            requested: false,
            frames: 0,
            slot: Arc::new(Mutex::new(None)),
        }
    }

    /// Call once per frame. Returns true when the PNG was written.
    pub fn tick(&mut self, ctx: &Context) -> bool {
        self.frames += 1;
        ctx.request_repaint();
        if !self.requested && self.frames >= 10 {
            let slot = Arc::clone(&self.slot);
            ctx.request_screenshot(move |img| {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(img);
            });
            self.requested = true;
        }
        let img = self
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(img) = img else { return false };
        let [w, h] = img.size;
        let mut rgba = Vec::with_capacity(w * h * 4);
        for p in &img.pixels {
            rgba.extend_from_slice(&p.to_array());
        }
        match image::save_buffer(
            &self.path,
            &rgba,
            w as u32,
            h as u32,
            image::ColorType::Rgba8,
        ) {
            Ok(()) => eprintln!("screenshot saved: {}", self.path.display()),
            Err(e) => eprintln!("screenshot failed: {e}"),
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_modes_are_mutually_exclusive_and_stick() {
        let mut layout = Layout {
            nav: true,
            quick: true,
            ..Layout::default()
        };
        assert_eq!(NavMode::of(&layout), None, "both on is no mode");
        NavMode::Sidebar.apply(&mut layout);
        assert_eq!(NavMode::of(&layout), Some(NavMode::Sidebar));
        assert!(!layout.quick);
        NavMode::ButtonBar.apply(&mut layout);
        assert_eq!(NavMode::of(&layout), Some(NavMode::ButtonBar));
        assert!(!layout.nav);
        NavMode::None.apply(&mut layout);
        assert_eq!(NavMode::of(&layout), Some(NavMode::None));
        assert!(!layout.nav && !layout.quick);
    }

    #[test]
    fn settings_roundtrip_and_sanitize() {
        let dir =
            std::env::temp_dir().join(format!("craft-biz-ui-settings-{}", std::process::id()));
        let p = dir.join("ui.json");
        let mut s = UiSettings {
            dark: true,
            zoom: 1.25,
            lang: "en".into(),
            layout: Layout {
                nav: false,
                ..Layout::default()
            },
            ..UiSettings::default()
        };
        for i in 0..12 {
            s.push_recent(Path::new(&format!("C:/db/{i}.db")));
        }
        s.push_recent(Path::new("C:/db/5.db"));
        assert_eq!(s.recent.len(), RECENT_MAX);
        assert_eq!(s.recent[0], Path::new("C:/db/5.db").display().to_string());
        assert_eq!(
            s.recent.iter().filter(|r| r.ends_with("5.db")).count(),
            1,
            "no duplicates"
        );
        s.save(&p).unwrap();
        assert_eq!(UiSettings::load(&p), s);
        std::fs::write(&p, br#"{"zoom": 99}"#).unwrap();
        assert_eq!(UiSettings::load(&p).zoom, ZOOM_MAX);
        assert_eq!(
            UiSettings::load(&p).layout,
            Layout::default(),
            "old ui.json without layout falls back to the default"
        );
        assert!(
            !UiSettings::load(&p).nav_collapse_ready,
            "old ui.json without nav collapse fields falls back to the default"
        );
        std::fs::write(&p, b"junk").unwrap();
        assert_eq!(UiSettings::load(&p), UiSettings::default());
        let mut groups = UiSettings::default();
        let names = vec!["Host".to_string(), "Files".to_string()];
        groups.collapse_nav_groups_except(&names, Some("Host"));
        assert!(groups.nav_collapse_ready);
        assert!(!groups.nav_group_collapsed("Host"));
        assert!(groups.nav_group_collapsed("Files"));
        groups.toggle_nav_group("Files");
        assert!(!groups.nav_group_collapsed("Files"));
        groups.toggle_nav_group("Host");
        assert!(groups.nav_group_collapsed("Host"));
        groups.expand_nav_group("Host");
        assert!(!groups.nav_group_collapsed("Host"));
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(
            settings_path(Path::new("C:/x/app.db")),
            Path::new("C:/x").join("ui.json")
        );
    }

    fn action_id(i: &crate::menu::Item) -> Option<String> {
        match &i.kind {
            crate::menu::Kind::Action(id) => Some(id.clone()),
            _ => None,
        }
    }

    #[test]
    fn theme_menu_lists_standard_pair_then_every_skin() {
        let s = UiSettings::default();
        let items = theme_items(&s, false);
        let ids: Vec<String> = items.iter().filter_map(action_id).collect();
        assert_eq!(ids[0], "shell.theme_dark");
        assert_eq!(ids[1], "shell.theme_light");
        for skin in SkinId::ALL {
            assert!(
                ids.contains(&format!("shell.skin.{skin:?}")),
                "missing {skin:?} in {ids:?}"
            );
        }
        // Standard light is the default and is the checked entry.
        let checked: Vec<String> = items
            .iter()
            .filter(|i| i.checked == Some(true))
            .filter_map(action_id)
            .collect();
        assert_eq!(checked, vec!["shell.theme_light".to_string()]);
    }

    #[test]
    fn picking_a_skin_sets_tokens_and_dark_mode_and_standard_clears_it() {
        let ctx = Context::default();
        let mut s = UiSettings::default();
        assert!(select_skin(&ctx, &mut s, "BattleConsole"));
        assert_eq!(s.skin.as_deref(), Some("BattleConsole"));
        assert!(s.dark, "Battle Console is a dark skin");
        let want = SkinId::BattleConsole
            .palette(SkinId::BattleConsole.recommended_decor())
            .tokens();
        assert_eq!(theme::current(&ctx).canvas, want.canvas);
        let checked: Vec<String> = theme_items(&s, false)
            .iter()
            .filter(|i| i.checked == Some(true))
            .filter_map(action_id)
            .collect();
        assert_eq!(checked, vec!["shell.skin.BattleConsole".to_string()]);

        // The light/dark toggle keeps the skin family: a dark skin goes to its light partner.
        set_dark(&ctx, &mut s, false);
        let now = s.skin.clone().unwrap_or_default();
        assert!(!s.dark);
        assert_ne!(now, "BattleConsole");
        assert!(skin_by_name(&now).is_some_and(|k| k.is_light()));

        // Standard Dark from the menu drops the skin and the override tokens.
        assert!(!select_skin(&ctx, &mut s, "NoSuchSkin"));
        use_standard(&ctx, &mut s, true);
        assert_eq!(s.skin, None);
        assert!(s.dark);
        assert_eq!(theme::current(&ctx).canvas, theme::tokens(true).canvas);
    }

    #[test]
    fn old_settings_without_a_skin_still_load() {
        let s: UiSettings = serde_json::from_str(r#"{"dark":true,"zoom":1.0}"#).unwrap();
        assert_eq!(s.skin, None);
        assert!(s.dark);
    }
}
