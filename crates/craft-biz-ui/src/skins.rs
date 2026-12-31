//! DJCraft-inspired skin engine and luminous cockpit widgets, shared by the craft apps.
//! Moved here from devcraft on 2026-12-02 so every app uses one copy.
//!
//! Ships 9 curated studio palettes (Battle Console, Cockpit Dark, Club Midnight,
//! Carbon Deck, Shocking Pink Club, Synthwave Outrun, Starship Console,
//! Baroque Velvet & Gold, Daylight Studio) with configurable card decorations
//! (DropShadow, NeonGlow, LcarsBracket, OrnateDoubleBorder, Clean), six animated
//! background backdrops (Solid, Brushed Metal, Carbon Weave, Sparkle Club,
//! Starfield Warp, Baroque Damask), vector-painted status LEDs, and a Sun/Moon
//! light-mode toggle that preserves >= 7:1 contrast in Daylight Studio.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::a11y::AutomationId;
use egui::{
    self, Color32, CornerRadius, Frame, Margin, RichText, Shadow, Stroke, StrokeKind, Visuals,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CardDecorStyle {
    Clean,
    #[default]
    DropShadow,
    NeonGlow,
    OrnateDoubleBorder,
    LcarsBracket,
}

impl CardDecorStyle {
    pub const ALL: [Self; 5] = [
        Self::Clean,
        Self::DropShadow,
        Self::NeonGlow,
        Self::OrnateDoubleBorder,
        Self::LcarsBracket,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => "Clean Flat",
            Self::DropShadow => "Bold Drop Shadow",
            Self::NeonGlow => "Neon Outer Glow",
            Self::OrnateDoubleBorder => "Baroque Double Frame",
            Self::LcarsBracket => "Pill Bracket",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackdropStyle {
    #[default]
    SparkleClub,
    Solid,
    BrushedMetal,
    CarbonWeave,
    StarfieldWarp,
    BaroqueDamask,
    RobotCircuit,
}

impl BackdropStyle {
    pub const ALL: [Self; 7] = [
        Self::SparkleClub,
        Self::Solid,
        Self::BrushedMetal,
        Self::CarbonWeave,
        Self::StarfieldWarp,
        Self::BaroqueDamask,
        Self::RobotCircuit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SparkleClub => "Sparkle Club",
            Self::Solid => "Solid",
            Self::BrushedMetal => "Brushed Metal",
            Self::CarbonWeave => "Carbon Weave",
            Self::StarfieldWarp => "Starfield Warp",
            Self::BaroqueDamask => "Baroque Gold Damask",
            Self::RobotCircuit => "Robot Circuit & Gears",
        }
    }

    /// Animated backdrops need a repaint loop; static ones paint once.
    pub fn animated(self) -> bool {
        matches!(
            self,
            Self::SparkleClub | Self::StarfieldWarp | Self::RobotCircuit
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SkinId {
    #[default]
    BattleConsole,
    CockpitDark,
    ClubMidnight,
    CarbonDeck,
    ShockingPink,
    SynthwaveOutrun,
    LcarsStarfleet,
    BaroqueGold,
    DaylightStudio,
    /// Warm paper and ink, for reading-heavy apps (WikiCraft). Light.
    ArchivePaper,
    /// Archive Paper at night: dark sepia, cream text, amber accent.
    ArchivePaperNight,
}

impl SkinId {
    pub const ALL: [Self; 11] = [
        Self::BattleConsole,
        Self::CockpitDark,
        Self::ClubMidnight,
        Self::CarbonDeck,
        Self::ShockingPink,
        Self::SynthwaveOutrun,
        Self::LcarsStarfleet,
        Self::BaroqueGold,
        Self::DaylightStudio,
        Self::ArchivePaper,
        Self::ArchivePaperNight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BattleConsole => "Battle Console",
            Self::CockpitDark => "Cockpit Dark",
            Self::ClubMidnight => "Club Midnight",
            Self::CarbonDeck => "Carbon Deck",
            Self::ShockingPink => "Shocking Pink Club",
            Self::SynthwaveOutrun => "Synthwave Outrun",
            Self::LcarsStarfleet => "Starship Console",
            Self::BaroqueGold => "Baroque Velvet & Gold",
            Self::DaylightStudio => "Daylight Studio (Light)",
            Self::ArchivePaper => "Archive Paper (Light)",
            Self::ArchivePaperNight => "Archive Paper Night",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::BattleConsole => "Battle",
            Self::CockpitDark => "Cockpit",
            Self::ClubMidnight => "Midnight",
            Self::CarbonDeck => "Carbon",
            Self::ShockingPink => "Pink",
            Self::SynthwaveOutrun => "Synthwave",
            Self::LcarsStarfleet => "Starship",
            Self::BaroqueGold => "Baroque",
            Self::DaylightStudio => "Daylight",
            Self::ArchivePaper => "Paper",
            Self::ArchivePaperNight => "Paper Night",
        }
    }

    pub fn recommended_decor(self) -> CardDecorStyle {
        match self {
            Self::LcarsStarfleet => CardDecorStyle::LcarsBracket,
            Self::BaroqueGold => CardDecorStyle::OrnateDoubleBorder,
            Self::ShockingPink | Self::SynthwaveOutrun => CardDecorStyle::NeonGlow,
            Self::DaylightStudio | Self::ArchivePaper => CardDecorStyle::Clean,
            Self::ArchivePaperNight => CardDecorStyle::OrnateDoubleBorder,
            _ => CardDecorStyle::DropShadow,
        }
    }

    pub fn recommended_backdrop(self) -> BackdropStyle {
        match self {
            Self::LcarsStarfleet => BackdropStyle::StarfieldWarp,
            Self::BaroqueGold => BackdropStyle::BaroqueDamask,
            Self::CarbonDeck => BackdropStyle::CarbonWeave,
            Self::DaylightStudio | Self::ArchivePaper | Self::ArchivePaperNight => {
                BackdropStyle::Solid
            }
            _ => BackdropStyle::SparkleClub,
        }
    }

    /// Light palette (Daylight Studio, Archive Paper).
    pub fn is_light(self) -> bool {
        self.palette(CardDecorStyle::Clean).is_light
    }

    /// The skin the Sun/Moon toggle goes to from a dark skin.
    pub fn light_partner(self) -> Self {
        match self {
            Self::ArchivePaperNight => Self::ArchivePaper,
            _ => Self::DaylightStudio,
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&s| s == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn palette(self, decor: CardDecorStyle) -> SkinPalette {
        match self {
            Self::BattleConsole => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(9, 10, 14),
                chassis: Color32::from_rgb(16, 19, 26),
                card_fill: Color32::from_rgb(23, 27, 36),
                card_border: Color32::from_rgb(54, 62, 82),
                text_primary: Color32::from_rgb(244, 246, 250),
                text_secondary: Color32::from_rgb(176, 184, 200),
                accent_a: Color32::from_rgb(56, 189, 248), // Electric Cyan
                accent_b: Color32::from_rgb(239, 68, 68),  // Battle Crimson
                accent_ok: Color32::from_rgb(52, 211, 153), // Emerald
                accent_warn: Color32::from_rgb(250, 204, 21), // Gold
                decor,
            },
            Self::CockpitDark => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(11, 16, 23),
                chassis: Color32::from_rgb(18, 25, 36),
                card_fill: Color32::from_rgb(23, 31, 44),
                card_border: Color32::from_rgb(51, 65, 85),
                text_primary: Color32::from_rgb(243, 246, 250),
                text_secondary: Color32::from_rgb(186, 198, 214),
                accent_a: Color32::from_rgb(96, 165, 250),
                accent_b: Color32::from_rgb(248, 113, 113),
                accent_ok: Color32::from_rgb(52, 211, 153),
                accent_warn: Color32::from_rgb(251, 191, 36),
                decor,
            },
            Self::ClubMidnight => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(8, 12, 20),
                chassis: Color32::from_rgb(15, 23, 38),
                card_fill: Color32::from_rgb(20, 31, 52),
                card_border: Color32::from_rgb(48, 70, 108),
                text_primary: Color32::from_rgb(240, 246, 255),
                text_secondary: Color32::from_rgb(170, 188, 216),
                accent_a: Color32::from_rgb(56, 189, 248),
                accent_b: Color32::from_rgb(167, 139, 250),
                accent_ok: Color32::from_rgb(45, 212, 191),
                accent_warn: Color32::from_rgb(251, 191, 36),
                decor,
            },
            Self::CarbonDeck => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(14, 16, 20),
                chassis: Color32::from_rgb(24, 28, 34),
                card_fill: Color32::from_rgb(30, 35, 43),
                card_border: Color32::from_rgb(64, 72, 86),
                text_primary: Color32::from_rgb(245, 247, 250),
                text_secondary: Color32::from_rgb(176, 184, 196),
                accent_a: Color32::from_rgb(20, 184, 166), // Machined Teal
                accent_b: Color32::from_rgb(249, 115, 22), // Safety Orange
                accent_ok: Color32::from_rgb(96, 165, 250),
                accent_warn: Color32::from_rgb(244, 63, 94),
                decor,
            },
            Self::ShockingPink => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(20, 4, 18),
                chassis: Color32::from_rgb(34, 8, 30),
                card_fill: Color32::from_rgb(44, 11, 38),
                card_border: Color32::from_rgb(255, 46, 151),
                text_primary: Color32::from_rgb(255, 245, 252),
                text_secondary: Color32::from_rgb(255, 182, 224),
                accent_a: Color32::from_rgb(255, 20, 147), // Shocking Pink
                accent_b: Color32::from_rgb(0, 245, 255),  // Electric Cyan
                accent_ok: Color32::from_rgb(163, 255, 18), // Acid Lime
                accent_warn: Color32::from_rgb(255, 215, 0), // Hot Gold
                decor,
            },
            Self::SynthwaveOutrun => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(16, 8, 30),
                chassis: Color32::from_rgb(25, 13, 46),
                card_fill: Color32::from_rgb(33, 17, 58),
                card_border: Color32::from_rgb(126, 58, 178),
                text_primary: Color32::from_rgb(252, 244, 255),
                text_secondary: Color32::from_rgb(212, 188, 235),
                accent_a: Color32::from_rgb(34, 211, 238), // Neon Cyan
                accent_b: Color32::from_rgb(236, 72, 153), // Hot Magenta
                accent_ok: Color32::from_rgb(74, 222, 128), // Acid Mint
                accent_warn: Color32::from_rgb(251, 146, 60), // Sunset Orange
                decor,
            },
            Self::LcarsStarfleet => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(6, 6, 10),
                chassis: Color32::from_rgb(14, 14, 20),
                card_fill: Color32::from_rgb(20, 20, 28),
                card_border: Color32::from_rgb(255, 153, 51),
                text_primary: Color32::from_rgb(255, 244, 224),
                text_secondary: Color32::from_rgb(214, 194, 170),
                accent_a: Color32::from_rgb(255, 153, 51), // LCARS Amber
                accent_b: Color32::from_rgb(204, 153, 204), // LCARS Lavender
                accent_ok: Color32::from_rgb(102, 204, 153),
                accent_warn: Color32::from_rgb(255, 204, 102),
                decor,
            },
            Self::BaroqueGold => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(18, 9, 14),
                chassis: Color32::from_rgb(30, 14, 22),
                card_fill: Color32::from_rgb(38, 18, 28),
                card_border: Color32::from_rgb(212, 175, 55), // Antique Gold
                text_primary: Color32::from_rgb(252, 246, 232),
                text_secondary: Color32::from_rgb(220, 202, 170),
                accent_a: Color32::from_rgb(212, 175, 55),
                accent_b: Color32::from_rgb(225, 92, 122),
                accent_ok: Color32::from_rgb(82, 204, 150),
                accent_warn: Color32::from_rgb(245, 185, 66),
                decor,
            },
            Self::ArchivePaper => SkinPalette {
                is_light: true,
                canvas: Color32::from_rgb(236, 228, 211),
                chassis: Color32::from_rgb(244, 238, 224),
                card_fill: Color32::from_rgb(251, 248, 240),
                card_border: Color32::from_rgb(176, 158, 126),
                text_primary: Color32::from_rgb(28, 22, 16), // Iron-gall ink
                text_secondary: Color32::from_rgb(78, 62, 44), // Sepia
                accent_a: Color32::from_rgb(122, 52, 18),    // Oxblood
                accent_b: Color32::from_rgb(30, 78, 118),    // Ink blue
                accent_ok: Color32::from_rgb(34, 104, 56),
                accent_warn: Color32::from_rgb(146, 78, 0),
                decor,
            },
            Self::ArchivePaperNight => SkinPalette {
                is_light: false,
                canvas: Color32::from_rgb(22, 19, 15),
                chassis: Color32::from_rgb(30, 26, 21),
                card_fill: Color32::from_rgb(38, 33, 27),
                card_border: Color32::from_rgb(112, 94, 70),
                text_primary: Color32::from_rgb(242, 234, 216), // Cream
                text_secondary: Color32::from_rgb(204, 190, 164),
                accent_a: Color32::from_rgb(226, 174, 112), // Lamp amber
                accent_b: Color32::from_rgb(146, 184, 222),
                accent_ok: Color32::from_rgb(134, 202, 144),
                accent_warn: Color32::from_rgb(236, 182, 84),
                decor,
            },
            Self::DaylightStudio => SkinPalette {
                is_light: true,
                canvas: Color32::from_rgb(238, 242, 247),
                chassis: Color32::from_rgb(246, 248, 252),
                card_fill: Color32::from_rgb(255, 255, 255),
                card_border: Color32::from_rgb(196, 206, 220),
                text_primary: Color32::from_rgb(11, 18, 32),
                text_secondary: Color32::from_rgb(51, 65, 85),
                accent_a: Color32::from_rgb(29, 78, 216), // Royal Blue
                accent_b: Color32::from_rgb(220, 38, 38), // Crisp Crimson
                accent_ok: Color32::from_rgb(5, 150, 105), // Deep Emerald
                accent_warn: Color32::from_rgb(162, 74, 8), // High-contrast Amber
                decor,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SkinPalette {
    pub is_light: bool,
    pub canvas: Color32,
    pub chassis: Color32,
    pub card_fill: Color32,
    pub card_border: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent_a: Color32,
    pub accent_b: Color32,
    pub accent_ok: Color32,
    pub accent_warn: Color32,
    pub decor: CardDecorStyle,
}

impl SkinPalette {
    /// The suite colour tokens for this palette, for apps that paint with
    /// [`crate::theme::Tokens`] (the back-office crafts) instead of the skin
    /// fields directly. Text keeps the skin's contrast guarantees (primary at
    /// least 7:1, secondary at least 4.5:1, tested below); `on_accent` is
    /// whichever of near-black and white reads better on the accent.
    pub fn tokens(&self) -> crate::theme::Tokens {
        let dark_ink = Color32::from_rgb(0x07, 0x0A, 0x12);
        let on_accent = if crate::theme::contrast(dark_ink, self.accent_a)
            >= crate::theme::contrast(Color32::WHITE, self.accent_a)
        {
            dark_ink
        } else {
            Color32::WHITE
        };
        let mix = |a: Color32, b: Color32, t: f32| {
            let m = |x: u8, y: u8| ((x as f32) * t + (y as f32) * (1.0 - t)).round() as u8;
            Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
        };
        crate::theme::Tokens {
            dark: !self.is_light,
            canvas: self.canvas,
            surface: self.card_fill,
            sunken: self.chassis,
            text: self.text_primary,
            text_weak: self.text_secondary,
            border: self.card_border,
            border_strong: self.text_secondary,
            accent: self.accent_a,
            on_accent,
            accent_soft: mix(self.accent_a, self.card_fill, 0.22),
            shadow: Color32::from_black_alpha(if self.is_light { 38 } else { 140 }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkinState {
    pub skin: SkinId,
    pub decor: CardDecorStyle,
    pub last_dark: SkinId,
    #[serde(default = "default_backdrop")]
    pub backdrop: BackdropStyle,
    #[serde(default = "default_intensity")]
    pub backdrop_intensity: f32,
    #[serde(default = "default_true")]
    pub animate_backdrop: bool,
    /// App folder under %LOCALAPPDATA% that holds skin.json. Not saved in the file.
    #[serde(skip, default = "default_app")]
    pub app: String,
}

fn default_app() -> String {
    "craft".to_string()
}

fn default_true() -> bool {
    true
}

fn default_backdrop() -> BackdropStyle {
    BackdropStyle::SparkleClub
}

fn default_intensity() -> f32 {
    1.0
}

impl Default for SkinState {
    fn default() -> Self {
        Self {
            skin: SkinId::BattleConsole,
            decor: CardDecorStyle::DropShadow,
            last_dark: SkinId::BattleConsole,
            backdrop: BackdropStyle::SparkleClub,
            backdrop_intensity: 1.0,
            animate_backdrop: true,
            app: default_app(),
        }
    }
}

impl SkinState {
    fn config_path(app: &str) -> PathBuf {
        let base = std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        base.join(app).join("skin.json")
    }

    /// Loads %LOCALAPPDATA%\<app>\skin.json, or the default skin when it is missing.
    pub fn load(app: &str) -> Self {
        let path = Self::config_path(app);
        let mut state = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<SkinState>(&s).ok())
            .unwrap_or_default();
        state.app = app.to_string();
        state
    }

    /// Writes %LOCALAPPDATA%\<app>\skin.json. An empty `app` never writes:
    /// apps give their tests a state with `app: String::new()` so a test that
    /// picks a skin cannot overwrite the user's file.
    pub fn save(&self) {
        if self.app.is_empty() {
            return;
        }
        let path = Self::config_path(&self.app);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }

    pub fn select(&mut self, skin: SkinId) {
        self.skin = skin;
        self.decor = skin.recommended_decor();
        self.backdrop = skin.recommended_backdrop();
        if !skin.is_light() {
            self.last_dark = skin;
        }
        self.save();
    }

    /// View > Interface Theme entries: every skin, the current one checked.
    /// Hand them to `AppMenus::theme`; route the ids back through
    /// [`SkinState::apply_menu_action`].
    pub fn menu_items(&self) -> Vec<crate::menu::Item> {
        SkinId::ALL
            .iter()
            .map(|&skin| {
                crate::menu::Item::action(skin.label(), &format!("skin.{skin:?}"))
                    .checked(self.skin == skin)
            })
            .collect()
    }

    /// Applies a menu id from [`SkinState::menu_items`]. False when the id is
    /// not a skin id, so the caller can try its other handlers.
    pub fn apply_menu_action(&mut self, id: &str) -> bool {
        let Some(name) = id.strip_prefix("skin.") else {
            return false;
        };
        let Some(skin) = SkinId::ALL
            .iter()
            .copied()
            .find(|skin| format!("{skin:?}") == name)
        else {
            return false;
        };
        self.select(skin);
        true
    }

    pub fn toggle_daylight(&mut self) {
        if self.skin.is_light() {
            // Back to dark: Archive Paper pairs with its night version,
            // other light skins return to the last dark skin.
            let target = if self.skin == SkinId::ArchivePaper {
                SkinId::ArchivePaperNight
            } else if self.last_dark.is_light() {
                SkinId::BattleConsole
            } else {
                self.last_dark
            };
            self.select(target);
        } else {
            self.last_dark = self.skin;
            self.select(self.skin.light_partner());
        }
    }

    pub fn palette(&self) -> SkinPalette {
        self.skin.palette(self.decor)
    }

    pub fn apply_to_ctx(&self, ctx: &egui::Context) {
        let p = self.palette();
        let mut visuals = if p.is_light {
            Visuals::light()
        } else {
            Visuals::dark()
        };
        visuals.panel_fill = p.canvas;
        visuals.window_fill = p.chassis;
        visuals.faint_bg_color = p.chassis;
        visuals.extreme_bg_color = if p.is_light {
            Color32::from_rgb(255, 255, 255)
        } else {
            p.canvas
        };
        visuals.override_text_color = Some(p.text_primary);
        // Without this egui fades the primary colour for `ui.weak()` text, which gave
        // grey on cream/white in the light skins. text_secondary is tested >= 4.5:1.
        visuals.weak_text_color = Some(p.text_secondary);
        // egui's own orange and red are too pale for text on the light skins.
        visuals.warn_fg_color = p.accent_warn;
        visuals.error_fg_color = crate::theme::tone_solid(crate::Tone::Danger, !p.is_light);
        visuals.widgets.noninteractive.bg_fill = p.card_fill;
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.card_border);
        visuals.widgets.inactive.bg_fill = p.chassis;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.card_border);
        visuals.widgets.hovered.bg_fill = if p.is_light {
            Color32::from_rgb(226, 234, 246)
        } else {
            p.card_fill
        };
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.4, p.accent_a);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.2, p.text_primary);
        // egui draws `.strong()` text in `widgets.active` fg colour, so it must be
        // the primary text colour, not a colour meant for an accent fill. Pressed
        // widgets therefore use the card fill with an accent outline.
        visuals.widgets.active.bg_fill = p.card_fill;
        visuals.widgets.active.bg_stroke = Stroke::new(1.6, p.accent_a);
        visuals.widgets.active.fg_stroke = Stroke::new(1.4, p.text_primary);
        visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
            p.accent_a.r(),
            p.accent_a.g(),
            p.accent_a.b(),
            if p.is_light { 50 } else { 72 },
        );
        visuals.selection.stroke = Stroke::new(1.4, p.accent_a);
        // Pin the side first: `set_visuals` only changes the theme in use, and Windows in the
        // other mode would swap these colours for egui's own on the next frame.
        ctx.set_theme(if p.is_light {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        });
        ctx.set_visuals(visuals);
    }
}

fn scale_alpha(base: u8, intensity: f32) -> u8 {
    ((base as f32) * intensity.clamp(0.15, 2.5)).clamp(0.0, 255.0) as u8
}

/// Paint a bold textured or dynamic underlay behind the central content.
///
/// Only ever paints inside the given `Ui` (the central panel): the rect comes
/// from `ui.max_rect()` and shapes go through `ui.painter()`, so the shell
/// chrome (menu bar, nav rail, status bar, detail dock) is never touched.
/// Ported from DJCraft's skin engine; accent fields stand in for deck colors.
pub fn paint_backdrop(
    ui: &egui::Ui,
    palette: &SkinPalette,
    style: BackdropStyle,
    time_sec: f32,
    energy: f32,
    intensity: f32,
) {
    let rect = ui.max_rect();
    if rect.is_negative() {
        return;
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, palette.canvas);
    let intensity = intensity.clamp(0.2, 2.0);

    match style {
        BackdropStyle::Solid => {}
        BackdropStyle::BrushedMetal => {
            let step = 4.0_f32;
            let mut y = rect.top();
            let mut row = 0u32;
            while y < rect.bottom() {
                let base_a = if row.is_multiple_of(3) {
                    115
                } else if row.is_multiple_of(2) {
                    68
                } else {
                    36
                };
                let alpha = scale_alpha(base_a, intensity);
                let col = if palette.is_light {
                    Color32::from_rgba_unmultiplied(15, 23, 42, alpha)
                } else {
                    Color32::from_rgba_unmultiplied(226, 232, 240, alpha)
                };
                painter.line_segment(
                    [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                    Stroke::new(1.6, col),
                );
                y += step;
                row += 1;
            }
            for i in 0..4 {
                let x0 = rect.left() + rect.width() * (0.08 + i as f32 * 0.27);
                painter.line_segment(
                    [
                        egui::pos2(x0, rect.top()),
                        egui::pos2(x0 + rect.height() * 0.35, rect.bottom()),
                    ],
                    Stroke::new(
                        56.0,
                        Color32::from_rgba_unmultiplied(
                            palette.accent_a.r(),
                            palette.accent_a.g(),
                            palette.accent_a.b(),
                            scale_alpha(if palette.is_light { 42 } else { 32 }, intensity),
                        ),
                    ),
                );
            }
        }
        BackdropStyle::CarbonWeave => {
            let step = 14.0_f32;
            let col_a = Color32::from_rgba_unmultiplied(
                palette.accent_a.r(),
                palette.accent_a.g(),
                palette.accent_a.b(),
                scale_alpha(if palette.is_light { 110 } else { 120 }, intensity),
            );
            let col_b = Color32::from_rgba_unmultiplied(
                palette.accent_b.r(),
                palette.accent_b.g(),
                palette.accent_b.b(),
                scale_alpha(if palette.is_light { 78 } else { 88 }, intensity),
            );
            let h = rect.height();
            let mut x = rect.left() - h;
            let mut idx = 0u32;
            while x < rect.right() + h {
                let col = if idx.is_multiple_of(2) { col_a } else { col_b };
                painter.line_segment(
                    [egui::pos2(x, rect.top()), egui::pos2(x + h, rect.bottom())],
                    Stroke::new(2.8, col),
                );
                painter.line_segment(
                    [egui::pos2(x + h, rect.top()), egui::pos2(x, rect.bottom())],
                    Stroke::new(2.4, col_b),
                );
                x += step;
                idx += 1;
            }
        }
        BackdropStyle::SparkleClub => {
            // Bold ambient club glow orbs
            for i in 0..8u32 {
                let fi = i as f32;
                let px = rect.left()
                    + rect.width()
                        * (0.08 + 0.84 * ((fi * 0.41 + time_sec * 0.04).sin() * 0.5 + 0.5));
                let py = rect.top()
                    + rect.height()
                        * (0.10 + 0.80 * ((fi * 0.59 + time_sec * 0.03).cos() * 0.5 + 0.5));
                let base = match i % 3 {
                    0 => palette.accent_a,
                    1 => palette.accent_b,
                    _ => palette.accent_ok,
                };
                let r = (120.0 + 55.0 * energy) * (0.8 + 0.25 * intensity);
                painter.circle_filled(
                    egui::pos2(px, py),
                    r,
                    Color32::from_rgba_unmultiplied(
                        base.r(),
                        base.g(),
                        base.b(),
                        scale_alpha(if palette.is_light { 62 } else { 78 }, intensity),
                    ),
                );
            }
            // Vivid animated diamond sparkles
            let accents = [
                palette.accent_a,
                palette.accent_b,
                palette.accent_ok,
                palette.accent_warn,
            ];
            for i in 0..96u32 {
                let seed_x = ((i.wrapping_mul(73856093) ^ 0x5A17) % 1000) as f32 / 1000.0;
                let seed_y = ((i.wrapping_mul(19349663) ^ 0x2F91) % 1000) as f32 / 1000.0;
                let phase = (i as f32) * 1.13 + time_sec * (2.0 + (i % 5) as f32 * 0.45);
                let twinkle = (phase.sin() * 0.5 + 0.5).powf(1.8);
                let x = rect.left() + seed_x * rect.width();
                let y = rect.top() + seed_y * rect.height();
                let col = accents[(i as usize) % accents.len()];
                let alpha = scale_alpha(
                    (70.0 + 185.0 * twinkle * (0.65 + 0.35 * energy)) as u8,
                    intensity,
                );
                let c = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha);
                let sz = (2.2 + 4.4 * twinkle) * (0.75 + 0.3 * intensity);
                painter.circle_filled(egui::pos2(x, y), sz * 0.55, c);
                if twinkle > 0.40 {
                    painter.line_segment(
                        [egui::pos2(x - sz * 2.0, y), egui::pos2(x + sz * 2.0, y)],
                        Stroke::new(1.5, c),
                    );
                    painter.line_segment(
                        [egui::pos2(x, y - sz * 2.0), egui::pos2(x, y + sz * 2.0)],
                        Stroke::new(1.5, c),
                    );
                }
            }
        }
        BackdropStyle::StarfieldWarp => {
            // LCARS tactical subspace grid + streaking warp stars
            let grid_step = 48.0_f32;
            let grid_col = Color32::from_rgba_unmultiplied(
                palette.accent_a.r(),
                palette.accent_a.g(),
                palette.accent_a.b(),
                scale_alpha(48, intensity),
            );
            let mut gx = rect.left();
            while gx < rect.right() {
                painter.line_segment(
                    [egui::pos2(gx, rect.top()), egui::pos2(gx, rect.bottom())],
                    Stroke::new(1.0, grid_col),
                );
                gx += grid_step;
            }
            let mut gy = rect.top();
            while gy < rect.bottom() {
                painter.line_segment(
                    [egui::pos2(rect.left(), gy), egui::pos2(rect.right(), gy)],
                    Stroke::new(1.0, grid_col),
                );
                gy += grid_step;
            }
            // Radial warp star streaks from viewport center
            let center = rect.center();
            let max_r = rect.width().hypot(rect.height()) * 0.55;
            for i in 0..110u32 {
                let angle =
                    ((i.wrapping_mul(2654435761) % 3600) as f32 / 3600.0) * std::f32::consts::TAU;
                let speed = 0.14 + (i % 7) as f32 * 0.04 + energy * 0.12;
                let depth = ((i as f32) * 0.173 + time_sec * speed).fract();
                let r0 = depth * depth * max_r;
                let streak = (10.0 + 48.0 * depth) * (0.7 + 0.35 * intensity);
                let dir = egui::vec2(angle.cos(), angle.sin());
                let p0 = center + dir * r0;
                let p1 = center + dir * (r0 + streak);
                let col = match i % 4 {
                    0 => palette.accent_a,
                    1 => palette.accent_b,
                    2 => palette.accent_ok,
                    _ => Color32::WHITE,
                };
                let alpha = scale_alpha((60.0 + 190.0 * depth) as u8, intensity);
                painter.line_segment(
                    [p0, p1],
                    Stroke::new(
                        1.0 + 1.8 * depth,
                        Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha),
                    ),
                );
            }
        }
        BackdropStyle::BaroqueDamask => {
            // Bold gilded diamond lattice & ornate rosette medallion filigree
            let tile = 54.0_f32;
            let gold = palette.card_border;
            let line_col = Color32::from_rgba_unmultiplied(
                gold.r(),
                gold.g(),
                gold.b(),
                scale_alpha(115, intensity),
            );
            let accent_col = Color32::from_rgba_unmultiplied(
                palette.accent_a.r(),
                palette.accent_a.g(),
                palette.accent_a.b(),
                scale_alpha(72, intensity),
            );
            let mut y = rect.top() - tile;
            let mut row = 0u32;
            while y < rect.bottom() + tile {
                let mut x = rect.left() - tile
                    + if row.is_multiple_of(2) {
                        0.0
                    } else {
                        tile * 0.5
                    };
                while x < rect.right() + tile {
                    let cx = x + tile * 0.5;
                    let cy = y + tile * 0.5;
                    let r = tile * 0.44;
                    let top = egui::pos2(cx, cy - r);
                    let right = egui::pos2(cx + r, cy);
                    let bot = egui::pos2(cx, cy + r);
                    let left = egui::pos2(cx - r, cy);
                    // Outer diamond trellis
                    painter.line_segment([top, right], Stroke::new(1.6, line_col));
                    painter.line_segment([right, bot], Stroke::new(1.6, line_col));
                    painter.line_segment([bot, left], Stroke::new(1.6, line_col));
                    painter.line_segment([left, top], Stroke::new(1.6, line_col));
                    // Inner gilded rosette medallion
                    painter.circle_stroke(egui::pos2(cx, cy), r * 0.42, Stroke::new(1.5, line_col));
                    painter.circle_filled(egui::pos2(cx, cy), r * 0.16, accent_col);
                    x += tile;
                }
                y += tile * 0.85;
                row += 1;
            }
        }
        BackdropStyle::RobotCircuit => {
            // Procedural PCB traces, chamfered elbows, servo gears, and subtle robot-visor tiles
            let tile = 96.0_f32;
            let trace_col = Color32::from_rgba_unmultiplied(
                palette.accent_a.r(),
                palette.accent_a.g(),
                palette.accent_a.b(),
                scale_alpha(58, intensity),
            );
            let node_col = Color32::from_rgba_unmultiplied(
                palette.accent_b.r(),
                palette.accent_b.g(),
                palette.accent_b.b(),
                scale_alpha(72, intensity),
            );
            let chassis_col = Color32::from_rgba_unmultiplied(
                palette.card_border.r(),
                palette.card_border.g(),
                palette.card_border.b(),
                scale_alpha(68, intensity),
            );

            let mut row = 0u32;
            let mut y = rect.top();
            while y < rect.bottom() + tile {
                let mut col = 0u32;
                let mut x = rect.left();
                while x < rect.right() + tile {
                    let cx = x + tile * 0.5;
                    let cy = y + tile * 0.5;

                    let p0 = egui::pos2(x + 8.0, y + 18.0);
                    let p1 = egui::pos2(x + tile * 0.42, y + 18.0);
                    let p2 = egui::pos2(x + tile * 0.58, y + 34.0);
                    let p3 = egui::pos2(x + tile - 10.0, y + 34.0);
                    painter.line_segment([p0, p1], Stroke::new(1.3, trace_col));
                    painter.line_segment([p1, p2], Stroke::new(1.3, trace_col));
                    painter.line_segment([p2, p3], Stroke::new(1.3, trace_col));
                    painter.circle_stroke(p0, 3.0, Stroke::new(1.2, node_col));
                    painter.circle_filled(p3, 2.4, trace_col);

                    if (row + col).is_multiple_of(2) {
                        let gr = 14.0_f32;
                        painter.circle_stroke(
                            egui::pos2(cx, cy + 14.0),
                            gr,
                            Stroke::new(1.3, chassis_col),
                        );
                        painter.circle_stroke(
                            egui::pos2(cx, cy + 14.0),
                            5.0,
                            Stroke::new(1.1, trace_col),
                        );
                        for tooth in 0..6u32 {
                            let ang =
                                (tooth as f32) * std::f32::consts::FRAC_PI_3 + time_sec * 0.12;
                            let a = egui::pos2(cx + ang.cos() * gr, cy + 14.0 + ang.sin() * gr);
                            let b = egui::pos2(
                                cx + ang.cos() * (gr + 4.5),
                                cy + 14.0 + ang.sin() * (gr + 4.5),
                            );
                            painter.line_segment([a, b], Stroke::new(2.0, chassis_col));
                        }
                    } else {
                        let head = egui::Rect::from_center_size(
                            egui::pos2(cx, cy + 16.0),
                            egui::vec2(26.0, 20.0),
                        );
                        painter.rect_stroke(
                            head,
                            CornerRadius::same(4),
                            Stroke::new(1.3, chassis_col),
                            StrokeKind::Inside,
                        );
                        painter.line_segment(
                            [egui::pos2(cx, head.top()), egui::pos2(cx, head.top() - 7.0)],
                            Stroke::new(1.2, chassis_col),
                        );
                        painter.circle_filled(egui::pos2(cx, head.top() - 8.5), 2.2, node_col);
                        painter.circle_filled(egui::pos2(cx - 5.5, cy + 15.5), 2.2, trace_col);
                        painter.circle_filled(egui::pos2(cx + 5.5, cy + 15.5), 2.2, trace_col);
                    }

                    x += tile;
                    col += 1;
                }
                y += tile;
                row += 1;
            }
        }
    }
}

/// DJCraft-inspired skin-aware card frame with DropShadow, NeonGlow, LCARS, or Baroque accents.
pub fn skin_card<R>(
    ui: &mut egui::Ui,
    palette: &SkinPalette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let corner = match palette.decor {
        CardDecorStyle::LcarsBracket => CornerRadius::same(14),
        CardDecorStyle::OrnateDoubleBorder => CornerRadius::same(4),
        _ => CornerRadius::same(9),
    };
    let shadow = match palette.decor {
        CardDecorStyle::Clean => Shadow::NONE,
        CardDecorStyle::DropShadow => Shadow {
            offset: [3, 4],
            blur: 14,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(
                0,
                0,
                0,
                if palette.is_light { 36 } else { 130 },
            ),
        },
        CardDecorStyle::NeonGlow => Shadow {
            offset: [0, 0],
            blur: 16,
            spread: 1,
            color: Color32::from_rgba_unmultiplied(
                palette.accent_a.r(),
                palette.accent_a.g(),
                palette.accent_a.b(),
                if palette.is_light { 60 } else { 115 },
            ),
        },
        CardDecorStyle::OrnateDoubleBorder => Shadow {
            offset: [2, 3],
            blur: 10,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(
                palette.card_border.r(),
                palette.card_border.g(),
                palette.card_border.b(),
                68,
            ),
        },
        CardDecorStyle::LcarsBracket => Shadow {
            offset: [0, 0],
            blur: 10,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(
                palette.accent_a.r(),
                palette.accent_a.g(),
                palette.accent_a.b(),
                70,
            ),
        },
    };
    let border_col = match palette.decor {
        CardDecorStyle::NeonGlow => palette.accent_a,
        _ => palette.card_border,
    };

    let inner_resp = Frame::new()
        .fill(palette.card_fill)
        .stroke(Stroke::new(1.3, border_col))
        .shadow(shadow)
        .corner_radius(corner)
        .inner_margin(Margin::same(10))
        .show(ui, add_contents);

    let rect = inner_resp.response.rect;
    let painter = ui.painter();
    match palette.decor {
        CardDecorStyle::OrnateDoubleBorder => {
            painter.rect_stroke(
                rect.shrink(4.0),
                CornerRadius::same(2),
                Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(
                        palette.card_border.r(),
                        palette.card_border.g(),
                        palette.card_border.b(),
                        180,
                    ),
                ),
                StrokeKind::Inside,
            );
            for pt in [
                rect.left_top(),
                rect.right_top(),
                rect.left_bottom(),
                rect.right_bottom(),
            ] {
                painter.circle_filled(pt, 2.8, palette.accent_a);
            }
        }
        CardDecorStyle::LcarsBracket => {
            let left_bar = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 1.0, rect.top() + 8.0),
                egui::pos2(rect.left() + 5.5, rect.bottom() - 8.0),
            );
            painter.rect_filled(left_bar, CornerRadius::same(3), palette.accent_a);
            let top_pill = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 10.0, rect.top() + 1.0),
                egui::pos2(
                    (rect.left() + 68.0).min(rect.right() - 12.0),
                    rect.top() + 4.5,
                ),
            );
            painter.rect_filled(top_pill, CornerRadius::same(2), palette.accent_b);
        }
        CardDecorStyle::NeonGlow => {
            painter.rect_stroke(
                rect.shrink(2.0),
                CornerRadius::same(7),
                Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(
                        palette.accent_b.r(),
                        palette.accent_b.g(),
                        palette.accent_b.b(),
                        110,
                    ),
                ),
                StrokeKind::Inside,
            );
        }
        _ => {}
    }

    inner_resp
}

/// Vector-painted luminous status LED dot with subtle outer halo.
pub fn status_led(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    painter.circle_filled(
        center,
        5.5,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 58),
    );
    painter.circle_filled(center, 3.6, color);
}

/// Luminous KPI card with colored top accent strip, big value, LED sub-label, and optional clickthrough.
pub struct HeroKpi<'a> {
    pub label: &'a str,
    pub value: String,
    pub sub: String,
    pub accent: Color32,
    pub target_view: Option<usize>,
    pub hint: &'a str,
}

/// Narrowest KPI card that still fits its header row without clipping.
const KPI_MIN_CARD_WIDTH: f32 = 168.0;

/// How many KPI cards fit side by side: 4 on a wide page, fewer as the page
/// narrows (zoomed in, or with the chat dock open), never 0.
pub fn kpi_columns(available: f32, gap: f32) -> usize {
    let fit = ((available + gap) / (KPI_MIN_CARD_WIDTH + gap)).floor();
    (fit as usize).clamp(1, 4)
}

pub fn luminous_kpi_grid(
    ui: &mut egui::Ui,
    palette: &SkinPalette,
    items: &[HeroKpi<'_>],
) -> Option<usize> {
    let mut clicked_view = None;
    let cols = kpi_columns(ui.available_width(), ui.spacing().item_spacing.x);
    for chunk in items.chunks(cols) {
        ui.columns(cols, |row| {
            for (idx, item) in chunk.iter().enumerate() {
                row[idx].vertical(|ui| {
                    let resp = skin_card(ui, palette, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            status_led(ui, item.accent);
                            ui.label(
                                RichText::new(item.label)
                                    .size(12.0)
                                    .color(palette.text_secondary),
                            );
                            if item.target_view.is_some() {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(">")
                                                .size(11.5)
                                                .color(palette.text_secondary),
                                        );
                                    },
                                );
                            }
                        });
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(&item.value)
                                .size(24.0)
                                .strong()
                                .monospace()
                                .color(palette.text_primary),
                        );
                        if !item.sub.is_empty() {
                            ui.label(
                                RichText::new(&item.sub)
                                    .size(11.5)
                                    .color(palette.text_secondary),
                            );
                        }
                    });
                    // Colored top accent rail (DJCraft console bar)
                    let r = resp.response.rect;
                    let rail = egui::Rect::from_min_max(
                        egui::pos2(r.left() + 8.0, r.top() + 1.0),
                        egui::pos2(r.right() - 8.0, r.top() + 3.5),
                    );
                    ui.painter()
                        .rect_filled(rail, CornerRadius::same(2), item.accent);

                    if let Some(target) = item.target_view {
                        let card_resp = ui.interact(
                            r,
                            ui.scope_id().with(("hero_kpi", item.label)),
                            egui::Sense::click(),
                        );
                        if card_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            let corner = match palette.decor {
                                CardDecorStyle::LcarsBracket => CornerRadius::same(14),
                                CardDecorStyle::OrnateDoubleBorder => CornerRadius::same(4),
                                _ => CornerRadius::same(9),
                            };
                            ui.painter().rect_stroke(
                                r,
                                corner,
                                Stroke::new(1.8, item.accent),
                                StrokeKind::Inside,
                            );
                        }
                        let card_resp = if item.hint.is_empty() {
                            card_resp
                        } else {
                            card_resp.on_hover_text(item.hint)
                        };
                        if card_resp.clicked() {
                            clicked_view = Some(target);
                        }
                    }
                });
            }
        });
        ui.add_space(6.0);
    }
    clicked_view
}

/// Vector-painted 24x24 Sun / Crescent Moon toggle (Daylight Studio vs active dark skin).
pub fn theme_toggle_button(ui: &mut egui::Ui, is_light: bool) -> bool {
    let size = egui::vec2(24.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&resp);
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            visuals.bg_fill,
            visuals.bg_stroke,
            StrokeKind::Inside,
        );
        let center = rect.center();
        let painter = ui.painter();
        if !is_light {
            let sun = Color32::from_rgb(251, 191, 36);
            painter.circle_filled(center, 3.8, sun);
            for i in 0..8 {
                let angle = (i as f32) * std::f32::consts::TAU / 8.0;
                let dir = egui::vec2(angle.cos(), angle.sin());
                painter.line_segment(
                    [center + dir * 5.6, center + dir * 8.0],
                    Stroke::new(1.4, sun),
                );
            }
        } else {
            let moon = Color32::from_rgb(30, 41, 59);
            painter.circle_filled(center, 5.5, moon);
            painter.circle_filled(center + egui::vec2(2.6, -1.8), 4.6, visuals.bg_fill);
        }
    }
    resp.automation_id("shell.skin_daylight")
        .on_hover_text(crate::catalog::tr(
            "Toggle Daylight Studio / Dark Cockpit Skin",
        ))
        .clicked()
}

/// Compact toolbar skin cycler pill.
pub fn skin_toolbar_controls(ui: &mut egui::Ui, state: &mut SkinState) {
    let label = crate::catalog::trf("Skin: {skin}", &[("skin", &state.skin.short_label())]);
    if ui
        .button(label)
        .on_hover_text(crate::catalog::tr(
            "Cycle DJCraft-inspired cockpit skin (also in LLM & Settings)",
        ))
        .automation_id("shell.skin_cycle")
        .clicked()
    {
        let next = state.skin.next();
        state.select(next);
    }
    if theme_toggle_button(ui, state.skin.is_light()) {
        state.toggle_daylight();
    }
}

/// Skin & Card Decoration selector card for the Settings view.
pub fn skin_settings_card(ui: &mut egui::Ui, state: &mut SkinState) {
    let palette = state.palette();
    skin_card(ui, &palette, |ui| {
        ui.label(
            RichText::new(crate::catalog::tr(
                "Cockpit Skin & Visuals (DJCraft Engine)",
            ))
            .strong()
            .size(15.0)
            .color(palette.text_primary),
        );
        ui.label(
            RichText::new(crate::catalog::tr("Choose a studio palette and card frame style. Daylight Studio keeps >= 7:1 contrast."))
                .size(12.5)
                .color(palette.text_secondary),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for skin in SkinId::ALL {
                let selected = state.skin == skin;
                let btn = egui::Button::new(skin.label()).selected(selected);
                if ui.add(btn).clicked() {
                    state.select(skin);
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(crate::catalog::tr("Card frame:"))
                    .size(12.5)
                    .color(palette.text_secondary),
            );
            for decor in CardDecorStyle::ALL {
                let selected = state.decor == decor;
                if ui.selectable_label(selected, decor.label()).clicked() {
                    state.decor = decor;
                    state.save();
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(crate::catalog::tr("Backdrop (DJCraft underlay):"))
                    .size(12.5)
                    .color(palette.text_secondary),
            );
            for backdrop in BackdropStyle::ALL {
                let selected = state.backdrop == backdrop;
                if ui.selectable_label(selected, backdrop.label()).clicked() {
                    state.backdrop = backdrop;
                    state.save();
                }
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = ui.label(
                RichText::new(crate::catalog::tr("Backdrop intensity:"))
                    .size(12.5)
                    .color(palette.text_secondary),
            );
            let mut intensity = state.backdrop_intensity;
            // Named for screen readers via the label; the value is a plain label
            // (the slider's built-in drag value has no accessible name).
            if ui
                .add(egui::Slider::new(&mut intensity, 0.2..=2.0).show_value(false))
                .labelled_by(label.id)
                .changed()
            {
                state.backdrop_intensity = intensity;
                state.save();
            }
            ui.label(
                RichText::new(format!("{intensity:.1}x"))
                    .size(12.5)
                    .color(palette.text_secondary),
            );
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let mut animate = state.animate_backdrop;
            if ui
                .checkbox(&mut animate, crate::catalog::tr("Animate backdrop"))
                .on_hover_text(crate::catalog::tr("Animated backdrops repaint the central panel on a loop. Uncheck to freeze one still frame."))
                .changed()
            {
                state.animate_backdrop = animate;
                state.save();
            }
        });
        ui.label(
            RichText::new(crate::catalog::tr(
                "Picking a palette also applies its recommended frame and backdrop.",
            ))
            .size(12.0)
            .color(palette.text_secondary),
        );
    });
}

/// Frozen timestamp for a stilled animated backdrop: a fixed composition that
/// does not need the repaint loop.
pub const FROZEN_BACKDROP_TIME: f32 = 8.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;

    #[test]
    fn skin_menu_lists_every_skin_and_applies_its_own_ids() {
        let mut state = SkinState::default();
        let items = state.menu_items();
        assert_eq!(items.len(), SkinId::ALL.len());
        assert!(!state.apply_menu_action("auto"));
        assert!(!state.apply_menu_action("skin.NoSuchSkin"));
        assert!(!state.apply_menu_action("shell.theme_dark"));
        for skin in SkinId::ALL {
            assert!(state.apply_menu_action(&format!("skin.{skin:?}")));
            assert_eq!(state.skin, skin);
        }
    }
    /// Text must stay readable on every skin: primary text at least 7:1 and
    /// secondary text at least 4.5:1 against both the canvas and the card
    /// fill. Light grey on white is the failure this guards against.
    #[test]
    fn every_skin_keeps_text_contrast() {
        for skin in SkinId::ALL {
            for decor in CardDecorStyle::ALL {
                let p = skin.palette(decor);
                for (bg_name, bg) in [
                    ("canvas", p.canvas),
                    ("card", p.card_fill),
                    ("window", p.chassis),
                ] {
                    let primary = contrast(p.text_primary, bg);
                    let secondary = contrast(p.text_secondary, bg);
                    assert!(
                        primary >= 7.0,
                        "{skin:?}/{decor:?}: primary text on {bg_name} is {primary:.2}:1"
                    );
                    assert!(
                        secondary >= 4.5,
                        "{skin:?}/{decor:?}: secondary text on {bg_name} is {secondary:.2}:1"
                    );
                }
            }
        }
    }

    /// Bold (`.strong()`) and normal text as egui will actually draw them, after
    /// `apply_to_ctx`, against the panel and window fills. Regression test: the
    /// strong colour used to be the pressed-button colour (dark on dark, white
    /// on white).
    #[test]
    fn applied_visuals_keep_normal_and_bold_text_readable() {
        for skin in SkinId::ALL {
            let state = SkinState {
                skin,
                decor: skin.recommended_decor(),
                ..SkinState::default()
            };
            let ctx = egui::Context::default();
            state.apply_to_ctx(&ctx);
            let v = ctx.global_style().visuals.clone();
            for (bg_name, bg) in [("panel", v.panel_fill), ("window", v.window_fill)] {
                let normal = contrast(v.text_color(), bg);
                let strong = contrast(v.strong_text_color(), bg);
                for (what, c) in [("warning", v.warn_fg_color), ("error", v.error_fg_color)] {
                    let ratio = contrast(c, bg);
                    assert!(ratio >= 4.5, "{skin:?} {what} text {ratio:.2} on {bg:?}");
                }
                assert!(
                    normal >= 7.0,
                    "{skin:?}: text on {bg_name} is {normal:.2}:1"
                );
                assert!(
                    strong >= 7.0,
                    "{skin:?}: bold text on {bg_name} is {strong:.2}:1"
                );
            }
        }
    }

    /// Apps that paint with suite tokens get readable text from every skin:
    /// text and weak text on the surfaces they are drawn on, accent used as
    /// link and heading text, and text on an accent fill.
    #[test]
    fn skin_tokens_keep_suite_contrast() {
        for skin in SkinId::ALL {
            let t = skin.palette(skin.recommended_decor()).tokens();
            for (bg_name, bg) in [
                ("surface", t.surface),
                ("sunken", t.sunken),
                ("canvas", t.canvas),
            ] {
                let text = contrast(t.text, bg);
                let weak = contrast(t.text_weak, bg);
                let accent = contrast(t.accent, bg);
                assert!(text >= 7.0, "{skin:?}: text on {bg_name} is {text:.2}:1");
                assert!(
                    weak >= 4.5,
                    "{skin:?}: weak text on {bg_name} is {weak:.2}:1"
                );
                assert!(
                    accent >= 4.5,
                    "{skin:?}: accent text on {bg_name} is {accent:.2}:1"
                );
            }
            let on = contrast(t.on_accent, t.accent);
            assert!(on >= 4.5, "{skin:?}: on_accent is {on:.2}:1");
            assert_eq!(t.dark, !skin.palette(CardDecorStyle::Clean).is_light);
        }
    }

    /// The Sun/Moon toggle always lands on the other mode: every dark skin
    /// has a light partner, and Archive Paper pairs with its night version.
    #[test]
    fn light_partners_are_light_and_archive_paper_pairs_up() {
        for skin in SkinId::ALL {
            if !skin.is_light() {
                assert!(skin.light_partner().is_light(), "{skin:?}");
            }
        }
        assert!(SkinId::ArchivePaper.is_light());
        assert!(!SkinId::ArchivePaperNight.is_light());
        assert_eq!(
            SkinId::ArchivePaperNight.light_partner(),
            SkinId::ArchivePaper
        );
        assert_eq!(
            SkinId::BattleConsole.light_partner(),
            SkinId::DaylightStudio
        );
    }

    /// Each app keeps its own skin.json; the app name is never written into it.
    #[test]
    fn skin_state_is_scoped_per_app() {
        let state = SkinState {
            app: "splatcraft".to_string(),
            ..SkinState::default()
        };
        let json = serde_json::to_string(&state).unwrap_or_default();
        assert!(
            !json.contains("splatcraft"),
            "app name leaked into skin.json: {json}"
        );
        assert_eq!(SkinState::default().app, "craft");
    }

    /// With no app name nothing is written, even when a skin is picked.
    #[test]
    fn empty_app_never_writes() {
        let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        let stray = std::path::Path::new(&base).join("skin.json");
        let before = std::fs::metadata(&stray)
            .ok()
            .and_then(|m| m.modified().ok());
        let mut state = SkinState {
            app: String::new(),
            ..SkinState::default()
        };
        state.select(SkinId::BaroqueGold);
        state.toggle_daylight();
        let after = std::fs::metadata(&stray)
            .ok()
            .and_then(|m| m.modified().ok());
        assert_eq!(before, after, "an app-less state wrote {}", stray.display());
    }

    /// The backdrop must stay inside the central panel: every shape it emits
    /// has to be clipped to the panel rect, never the full window. Painting
    /// the full-window rect on the background layer reaches under the shell
    /// chrome and, on a struggling GPU, blanks the menu bar and nav rail.
    #[test]
    fn backdrop_never_paints_outside_central_rect() {
        let palette = SkinId::BattleConsole.palette(CardDecorStyle::DropShadow);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        // Fake shell chrome: a 214pt nav rail on the left and a 60pt menu bar
        // on top, mirroring `suite_nav` and `suite_top`.
        let central = egui::Rect::from_min_max(egui::pos2(214.0, 60.0), egui::pos2(1280.0, 800.0));
        for style in BackdropStyle::ALL {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let _ = ui.scope_builder(egui::UiBuilder::new().max_rect(central), |ui| {
                    // Mirror what CentralPanel does for its content Ui.
                    ui.shrink_clip_rect(central);
                    paint_backdrop(ui, &palette, style, FROZEN_BACKDROP_TIME, 0.5, 1.0);
                });
            });
            assert!(!output.shapes.is_empty(), "{style:?} painted nothing");
            for shape in &output.shapes {
                let clip = shape.clip_rect;
                if clip.is_negative() {
                    continue;
                }
                assert!(
                    central.contains_rect(clip),
                    "{style:?} escaped the central panel"
                );
            }
            output.textures_delta.clear();
        }
    }
}

#[cfg(test)]
mod weak_text_tests {
    use super::*;

    /// Applied once, a skin keeps its colours when Windows is in the other mode.
    #[test]
    fn apply_to_ctx_survives_the_other_system_theme() {
        for id in SkinId::ALL {
            let ctx = egui::Context::default();
            let mut st = SkinState {
                app: String::new(),
                ..SkinState::default()
            };
            st.skin = id;
            st.apply_to_ctx(&ctx);
            let p = st.palette();
            let system_theme = Some(if p.is_light {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
            let input = egui::RawInput {
                system_theme,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |_| {});
            out.textures_delta.clear();
            assert_eq!(ctx.global_style().visuals.panel_fill, p.canvas, "{id:?}");
        }
    }

    #[test]
    fn apply_to_ctx_sets_the_skin_weak_text_colour() {
        let ctx = egui::Context::default();
        for id in SkinId::ALL {
            let mut st = SkinState {
                app: String::new(),
                ..SkinState::default()
            };
            st.skin = id;
            st.apply_to_ctx(&ctx);
            let want = st.palette().text_secondary;
            assert_eq!(
                ctx.global_style().visuals.weak_text_color,
                Some(want),
                "{id:?}"
            );
        }
    }
}
