//! Shared 7-locale Craft UI internationalization (`i18n`) module.
//!
//! Pure-Rust compile-time dictionary for universal Craft desktop chrome
//! (menus, panels, skins, Help Center, LLM & Chat controls) across the 7
//! standard fleet locales (`en`, `de`, `fr`, `es`, `ja`, `ko`, `zh`).
//! CJK text renders cleanly via [`crate::theme::install_fonts`].
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use egui;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppLocale {
    #[default]
    En,
    De,
    Fr,
    Es,
    Ja,
    Ko,
    Zh,
}

impl AppLocale {
    pub const ALL: [Self; 7] = [
        Self::En,
        Self::De,
        Self::Fr,
        Self::Es,
        Self::Ja,
        Self::Ko,
        Self::Zh,
    ];

    pub fn all() -> &'static [Self] {
        &Self::ALL
    }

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

    pub fn from_code(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        let prefix = lower.split(['-', '_']).next().unwrap_or("en");
        match prefix {
            "de" => Self::De,
            "fr" => Self::Fr,
            "es" => Self::Es,
            "ja" | "jp" => Self::Ja,
            "ko" | "kr" => Self::Ko,
            "zh" | "cn" => Self::Zh,
            _ => Self::En,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::De => "Deutsch",
            Self::Fr => "Fran\u{00e7}ais",
            Self::Es => "Espa\u{00f1}ol",
            Self::Ja => "\u{65e5}\u{672c}\u{8a9e}",
            Self::Ko => "\u{d55c}\u{ad6d}\u{c5b4}",
            Self::Zh => "\u{4e2d}\u{6587}",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::En => "EN",
            Self::De => "DE",
            Self::Fr => "FR",
            Self::Es => "ES",
            Self::Ja => "JA",
            Self::Ko => "KO",
            Self::Zh => "ZH",
        }
    }

    /// Bridge for legacy `lang_de: bool` APIs in `craft-biz-ui`.
    pub fn is_de(self) -> bool {
        self == Self::De
    }
}

/// Persisted locale preference (`%LOCALAPPDATA%\<app>\locale.json`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LocaleState {
    pub locale: AppLocale,
    #[serde(skip)]
    pub app: String,
}

impl LocaleState {
    fn config_path(app: &str) -> PathBuf {
        let base = std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        base.join(app).join("locale.json")
    }

    pub fn load(app: &str) -> Self {
        let path = Self::config_path(app);
        let mut st = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default();
        st.app = app.to_string();
        st
    }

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

    pub fn select(&mut self, locale: AppLocale) {
        if self.locale != locale {
            self.locale = locale;
            self.save();
        }
    }
}

/// Universal Craft workstation UI chrome keys shared across all Craft apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChromeKey {
    File,
    Edit,
    View,
    Window,
    Help,
    Settings,
    Exit,
    Save,
    Refresh,
    Clear,
    Send,
    Cancel,
    Retry,
    Zoom,
    ResetZoom,
    ShowButtonbar,
    ShowSidebar,
    ShowChatDock,
    ShowStatusBar,
    InterfaceSkin,
    ResetLayout,
    Chat,
    LlmSettings,
    KeyboardShortcuts,
    GettingStarted,
    About,
}

impl ChromeKey {
    pub const ALL: [Self; 26] = [
        Self::File,
        Self::Edit,
        Self::View,
        Self::Window,
        Self::Help,
        Self::Settings,
        Self::Exit,
        Self::Save,
        Self::Refresh,
        Self::Clear,
        Self::Send,
        Self::Cancel,
        Self::Retry,
        Self::Zoom,
        Self::ResetZoom,
        Self::ShowButtonbar,
        Self::ShowSidebar,
        Self::ShowChatDock,
        Self::ShowStatusBar,
        Self::InterfaceSkin,
        Self::ResetLayout,
        Self::Chat,
        Self::LlmSettings,
        Self::KeyboardShortcuts,
        Self::GettingStarted,
        Self::About,
    ];
}

/// Compile-time lookup for universal Craft UI chrome strings.
pub fn t(key: ChromeKey, loc: AppLocale) -> &'static str {
    match (key, loc) {
        (ChromeKey::File, AppLocale::En) => "File",
        (ChromeKey::File, AppLocale::De) => "Datei",
        (ChromeKey::File, AppLocale::Fr) => "Fichier",
        (ChromeKey::File, AppLocale::Es) => "Archivo",
        (ChromeKey::File, AppLocale::Ja) => "\u{30d5}\u{30a1}\u{30a4}\u{30eb}",
        (ChromeKey::File, AppLocale::Ko) => "\u{d30c}\u{c77c}",
        (ChromeKey::File, AppLocale::Zh) => "\u{6587}\u{4ef6}",

        (ChromeKey::Edit, AppLocale::En) => "Edit",
        (ChromeKey::Edit, AppLocale::De) => "Bearbeiten",
        (ChromeKey::Edit, AppLocale::Fr) => "\u{00c9}dition",
        (ChromeKey::Edit, AppLocale::Es) => "Editar",
        (ChromeKey::Edit, AppLocale::Ja) => "\u{7de8}\u{96c6}",
        (ChromeKey::Edit, AppLocale::Ko) => "\u{d3b8}\u{c9d1}",
        (ChromeKey::Edit, AppLocale::Zh) => "\u{7f16}\u{8f91}",

        (ChromeKey::View, AppLocale::En) => "View",
        (ChromeKey::View, AppLocale::De) => "Ansicht",
        (ChromeKey::View, AppLocale::Fr) => "Affichage",
        (ChromeKey::View, AppLocale::Es) => "Ver",
        (ChromeKey::View, AppLocale::Ja) => "\u{8868}\u{793a}",
        (ChromeKey::View, AppLocale::Ko) => "\u{bcf4}\u{ae30}",
        (ChromeKey::View, AppLocale::Zh) => "\u{89c6}\u{56fe}",

        (ChromeKey::Window, AppLocale::En) => "Window",
        (ChromeKey::Window, AppLocale::De) => "Fenster",
        (ChromeKey::Window, AppLocale::Fr) => "Fen\u{00ea}tre",
        (ChromeKey::Window, AppLocale::Es) => "Ventana",
        (ChromeKey::Window, AppLocale::Ja) => "\u{30a6}\u{30a3}\u{30f3}\u{30c9}\u{30a6}",
        (ChromeKey::Window, AppLocale::Ko) => "\u{cc3d}",
        (ChromeKey::Window, AppLocale::Zh) => "\u{7a97}\u{53e3}",

        (ChromeKey::Help, AppLocale::En) => "Help",
        (ChromeKey::Help, AppLocale::De) => "Hilfe",
        (ChromeKey::Help, AppLocale::Fr) => "Aide",
        (ChromeKey::Help, AppLocale::Es) => "Ayuda",
        (ChromeKey::Help, AppLocale::Ja) => "\u{30d8}\u{30eb}\u{30d7}",
        (ChromeKey::Help, AppLocale::Ko) => "\u{b3c4}\u{c6c0}\u{b9d0}",
        (ChromeKey::Help, AppLocale::Zh) => "\u{5e2e}\u{52a9}",

        (ChromeKey::Settings, AppLocale::En) => "Settings",
        (ChromeKey::Settings, AppLocale::De) => "Einstellungen",
        (ChromeKey::Settings, AppLocale::Fr) => "Param\u{00e8}tres",
        (ChromeKey::Settings, AppLocale::Es) => "Ajustes",
        (ChromeKey::Settings, AppLocale::Ja) => "\u{8a2d}\u{5b9a}",
        (ChromeKey::Settings, AppLocale::Ko) => "\u{c124}\u{c815}",
        (ChromeKey::Settings, AppLocale::Zh) => "\u{8bbe}\u{7f6e}",

        (ChromeKey::Exit, AppLocale::En) => "Exit",
        (ChromeKey::Exit, AppLocale::De) => "Beenden",
        (ChromeKey::Exit, AppLocale::Fr) => "Quitter",
        (ChromeKey::Exit, AppLocale::Es) => "Salir",
        (ChromeKey::Exit, AppLocale::Ja) => "\u{7d42}\u{4e86}",
        (ChromeKey::Exit, AppLocale::Ko) => "\u{c885}\u{b8cc}",
        (ChromeKey::Exit, AppLocale::Zh) => "\u{9000}\u{51fa}",

        (ChromeKey::Save, AppLocale::En) => "Save",
        (ChromeKey::Save, AppLocale::De) => "Speichern",
        (ChromeKey::Save, AppLocale::Fr) => "Enregistrer",
        (ChromeKey::Save, AppLocale::Es) => "Guardar",
        (ChromeKey::Save, AppLocale::Ja) => "\u{4fdd}\u{5b58}",
        (ChromeKey::Save, AppLocale::Ko) => "\u{c800}\u{c7a5}",
        (ChromeKey::Save, AppLocale::Zh) => "\u{4fdd}\u{5b58}",

        (ChromeKey::Refresh, AppLocale::En) => "Refresh",
        (ChromeKey::Refresh, AppLocale::De) => "Aktualisieren",
        (ChromeKey::Refresh, AppLocale::Fr) => "Actualiser",
        (ChromeKey::Refresh, AppLocale::Es) => "Actualizar",
        (ChromeKey::Refresh, AppLocale::Ja) => "\u{66f4}\u{65b0}",
        (ChromeKey::Refresh, AppLocale::Ko) => "\u{c0c8}\u{b85c}\u{ace0}\u{ce68}",
        (ChromeKey::Refresh, AppLocale::Zh) => "\u{5237}\u{65b0}",

        (ChromeKey::Clear, AppLocale::En) => "Clear",
        (ChromeKey::Clear, AppLocale::De) => "Leeren",
        (ChromeKey::Clear, AppLocale::Fr) => "Effacer",
        (ChromeKey::Clear, AppLocale::Es) => "Limpiar",
        (ChromeKey::Clear, AppLocale::Ja) => "\u{30af}\u{30ea}\u{30a2}",
        (ChromeKey::Clear, AppLocale::Ko) => "\u{c9c0}\u{c6b0}\u{ae30}",
        (ChromeKey::Clear, AppLocale::Zh) => "\u{6e05}\u{7a7a}",

        (ChromeKey::Send, AppLocale::En) => "Send",
        (ChromeKey::Send, AppLocale::De) => "Senden",
        (ChromeKey::Send, AppLocale::Fr) => "Envoyer",
        (ChromeKey::Send, AppLocale::Es) => "Enviar",
        (ChromeKey::Send, AppLocale::Ja) => "\u{9001}\u{4fe1}",
        (ChromeKey::Send, AppLocale::Ko) => "\u{bcf4}\u{b0b4}\u{ae30}",
        (ChromeKey::Send, AppLocale::Zh) => "\u{53d1}\u{9001}",

        (ChromeKey::Cancel, AppLocale::En) => "Cancel",
        (ChromeKey::Cancel, AppLocale::De) => "Abbrechen",
        (ChromeKey::Cancel, AppLocale::Fr) => "Annuler",
        (ChromeKey::Cancel, AppLocale::Es) => "Cancelar",
        (ChromeKey::Cancel, AppLocale::Ja) => "\u{30ad}\u{30e3}\u{30f3}\u{30bb}\u{30eb}",
        (ChromeKey::Cancel, AppLocale::Ko) => "\u{cde8}\u{c18c}",
        (ChromeKey::Cancel, AppLocale::Zh) => "\u{53d6}\u{6d88}",

        (ChromeKey::Retry, AppLocale::En) => "Retry",
        (ChromeKey::Retry, AppLocale::De) => "Erneut versuchen",
        (ChromeKey::Retry, AppLocale::Fr) => "R\u{00e9}essayer",
        (ChromeKey::Retry, AppLocale::Es) => "Reintentar",
        (ChromeKey::Retry, AppLocale::Ja) => "\u{518d}\u{8a66}\u{884c}",
        (ChromeKey::Retry, AppLocale::Ko) => "\u{b2e4}\u{c2dc} \u{c2dc}\u{b3c4}",
        (ChromeKey::Retry, AppLocale::Zh) => "\u{91cd}\u{8bd5}",

        (ChromeKey::Zoom, AppLocale::En) => "Zoom",
        (ChromeKey::Zoom, AppLocale::De) => "Zoom",
        (ChromeKey::Zoom, AppLocale::Fr) => "Zoom",
        (ChromeKey::Zoom, AppLocale::Es) => "Zoom",
        (ChromeKey::Zoom, AppLocale::Ja) => "\u{30ba}\u{30fc}\u{30e0}",
        (ChromeKey::Zoom, AppLocale::Ko) => "\u{d655}\u{b300}/\u{cd95}\u{c18c}",
        (ChromeKey::Zoom, AppLocale::Zh) => "\u{7f29}\u{653e}",

        (ChromeKey::ResetZoom, AppLocale::En) => "Reset Zoom (100%)",
        (ChromeKey::ResetZoom, AppLocale::De) => "Zoom zur\u{00fc}cksetzen (100%)",
        (ChromeKey::ResetZoom, AppLocale::Fr) => "R\u{00e9}initialiser le zoom (100%)",
        (ChromeKey::ResetZoom, AppLocale::Es) => "Restablecer zoom (100%)",
        (ChromeKey::ResetZoom, AppLocale::Ja) => "\u{30ba}\u{30fc}\u{30e0}\u{3092}\u{30ea}\u{30bb}\u{30c3}\u{30c8} (100%)",
        (ChromeKey::ResetZoom, AppLocale::Ko) => "\u{d655}\u{b300} \u{cd08}\u{ae30}\u{d654} (100%)",
        (ChromeKey::ResetZoom, AppLocale::Zh) => "\u{91cd}\u{7f6e}\u{7f29}\u{653e} (100%)",

        (ChromeKey::ShowButtonbar, AppLocale::En) => "Show Buttonbar",
        (ChromeKey::ShowButtonbar, AppLocale::De) => "Schaltfl\u{00e4}chenleiste zeigen",
        (ChromeKey::ShowButtonbar, AppLocale::Fr) => "Afficher la barre d'onglets",
        (ChromeKey::ShowButtonbar, AppLocale::Es) => "Mostrar barra de botones",
        (ChromeKey::ShowButtonbar, AppLocale::Ja) => "\u{30dc}\u{30bf}\u{30f3}\u{30d0}\u{30fc}\u{3092}\u{8868}\u{793a}",
        (ChromeKey::ShowButtonbar, AppLocale::Ko) => "\u{bc84}\u{d2bc}\u{bc14} \u{d45c}\u{c2dc}",
        (ChromeKey::ShowButtonbar, AppLocale::Zh) => "\u{663e}\u{793a}\u{6309}\u{94ae}\u{680f}",

        (ChromeKey::ShowSidebar, AppLocale::En) => "Show Left Sidebar",
        (ChromeKey::ShowSidebar, AppLocale::De) => "Linke Seitenleiste zeigen",
        (ChromeKey::ShowSidebar, AppLocale::Fr) => "Afficher la barre lat\u{00e9}rale",
        (ChromeKey::ShowSidebar, AppLocale::Es) => "Mostrar barra lateral",
        (ChromeKey::ShowSidebar, AppLocale::Ja) => "\u{30b5}\u{30a4}\u{30c9}\u{30d0}\u{30fc}\u{3092}\u{8868}\u{793a}",
        (ChromeKey::ShowSidebar, AppLocale::Ko) => "\u{c67c}\u{cabd} \u{c0ac}\u{c774}\u{b4dc}\u{bc14} \u{d45c}\u{c2dc}",
        (ChromeKey::ShowSidebar, AppLocale::Zh) => "\u{663e}\u{793a}\u{5de6}\u{4fa7}\u{8fb9}\u{680f}",

        (ChromeKey::ShowChatDock, AppLocale::En) => "Show Chat Dock",
        (ChromeKey::ShowChatDock, AppLocale::De) => "Chat-Dock zeigen",
        (ChromeKey::ShowChatDock, AppLocale::Fr) => "Afficher le panneau Chat",
        (ChromeKey::ShowChatDock, AppLocale::Es) => "Mostrar panel de chat",
        (ChromeKey::ShowChatDock, AppLocale::Ja) => "\u{30c1}\u{30e3}\u{30c3}\u{30c8}\u{3092}\u{8868}\u{793a}",
        (ChromeKey::ShowChatDock, AppLocale::Ko) => "\u{cc44}\u{d305} \u{d328}\u{b110} \u{d45c}\u{c2dc}",
        (ChromeKey::ShowChatDock, AppLocale::Zh) => "\u{663e}\u{793a}\u{804a}\u{5929}\u{9762}\u{677f}",

        (ChromeKey::ShowStatusBar, AppLocale::En) => "Show Status Bar",
        (ChromeKey::ShowStatusBar, AppLocale::De) => "Statusleiste zeigen",
        (ChromeKey::ShowStatusBar, AppLocale::Fr) => "Afficher la barre d'\u{00e9}tat",
        (ChromeKey::ShowStatusBar, AppLocale::Es) => "Mostrar barra de estado",
        (ChromeKey::ShowStatusBar, AppLocale::Ja) => "\u{30b9}\u{30c6}\u{30fc}\u{30bf}\u{30b9}\u{30d0}\u{30fc}\u{3092}\u{8868}\u{793a}",
        (ChromeKey::ShowStatusBar, AppLocale::Ko) => "\u{c0c1}\u{d0dc} \u{d45c}\u{c2dc}\u{c904} \u{d45c}\u{c2dc}",
        (ChromeKey::ShowStatusBar, AppLocale::Zh) => "\u{663e}\u{793a}\u{72b6}\u{6001}\u{680f}",

        (ChromeKey::InterfaceSkin, AppLocale::En) => "Interface Skin",
        (ChromeKey::InterfaceSkin, AppLocale::De) => "Oberfl\u{00e4}chen-Skin",
        (ChromeKey::InterfaceSkin, AppLocale::Fr) => "Th\u{00e8}me d'interface",
        (ChromeKey::InterfaceSkin, AppLocale::Es) => "Estilo de interfaz",
        (ChromeKey::InterfaceSkin, AppLocale::Ja) => "\u{30b9}\u{30ad}\u{30f3}",
        (ChromeKey::InterfaceSkin, AppLocale::Ko) => "\u{c2a4}\u{d0a8}",
        (ChromeKey::InterfaceSkin, AppLocale::Zh) => "\u{754c}\u{9762}\u{76ae}\u{80a4}",

        (ChromeKey::ResetLayout, AppLocale::En) => "Reset Panel Layout",
        (ChromeKey::ResetLayout, AppLocale::De) => "Layout zur\u{00fc}cksetzen",
        (ChromeKey::ResetLayout, AppLocale::Fr) => "R\u{00e9}initialiser la disposition",
        (ChromeKey::ResetLayout, AppLocale::Es) => "Restablecer dise\u{00f1}o",
        (ChromeKey::ResetLayout, AppLocale::Ja) => "\u{30ec}\u{30a4}\u{30a2}\u{30a6}\u{30c8}\u{3092}\u{30ea}\u{30bb}\u{30c3}\u{30c8}",
        (ChromeKey::ResetLayout, AppLocale::Ko) => "\u{b808}\u{c774}\u{c544}\u{c6c3} \u{cd08}\u{ae30}\u{d654}",
        (ChromeKey::ResetLayout, AppLocale::Zh) => "\u{91cd}\u{7f6e}\u{5e03}\u{5c40}",

        (ChromeKey::Chat, AppLocale::En) => "Chat",
        (ChromeKey::Chat, AppLocale::De) => "Chat",
        (ChromeKey::Chat, AppLocale::Fr) => "Chat",
        (ChromeKey::Chat, AppLocale::Es) => "Chat",
        (ChromeKey::Chat, AppLocale::Ja) => "\u{30c1}\u{30e3}\u{30c3}\u{30c8}",
        (ChromeKey::Chat, AppLocale::Ko) => "\u{cc44}\u{d305}",
        (ChromeKey::Chat, AppLocale::Zh) => "\u{804a}\u{5929}",

        (ChromeKey::LlmSettings, AppLocale::En) => "LLM & AI",
        (ChromeKey::LlmSettings, AppLocale::De) => "LLM & KI",
        (ChromeKey::LlmSettings, AppLocale::Fr) => "LLM & IA",
        (ChromeKey::LlmSettings, AppLocale::Es) => "LLM e IA",
        (ChromeKey::LlmSettings, AppLocale::Ja) => "LLM / AI",
        (ChromeKey::LlmSettings, AppLocale::Ko) => "LLM / AI",
        (ChromeKey::LlmSettings, AppLocale::Zh) => "LLM \u{4e0e} AI",

        (ChromeKey::KeyboardShortcuts, AppLocale::En) => "Keyboard Shortcuts",
        (ChromeKey::KeyboardShortcuts, AppLocale::De) => "Tastenk\u{00fc}rzel",
        (ChromeKey::KeyboardShortcuts, AppLocale::Fr) => "Raccourcis clavier",
        (ChromeKey::KeyboardShortcuts, AppLocale::Es) => "Atajos de teclado",
        (ChromeKey::KeyboardShortcuts, AppLocale::Ja) => "\u{30ad}\u{30fc}\u{30dc}\u{30fc}\u{30c9}\u{30b7}\u{30e7}\u{30fc}\u{30c8}\u{30ab}\u{30c3}\u{30c8}",
        (ChromeKey::KeyboardShortcuts, AppLocale::Ko) => "\u{b2e8}\u{cd95}\u{d0a4}",
        (ChromeKey::KeyboardShortcuts, AppLocale::Zh) => "\u{5feb}\u{6377}\u{952e}",

        (ChromeKey::GettingStarted, AppLocale::En) => "Getting Started",
        (ChromeKey::GettingStarted, AppLocale::De) => "Erste Schritte",
        (ChromeKey::GettingStarted, AppLocale::Fr) => "D\u{00e9}marrage",
        (ChromeKey::GettingStarted, AppLocale::Es) => "Primeros pasos",
        (ChromeKey::GettingStarted, AppLocale::Ja) => "\u{306f}\u{3058}\u{3081}\u{306b}",
        (ChromeKey::GettingStarted, AppLocale::Ko) => "\u{c2dc}\u{c791}\u{d558}\u{ae30}",
        (ChromeKey::GettingStarted, AppLocale::Zh) => "\u{5feb}\u{901f}\u{5f00}\u{59cb}",

        (ChromeKey::About, AppLocale::En) => "About",
        (ChromeKey::About, AppLocale::De) => "\u{00dc}ber",
        (ChromeKey::About, AppLocale::Fr) => "\u{00c0} propos",
        (ChromeKey::About, AppLocale::Es) => "Acerca de",
        (ChromeKey::About, AppLocale::Ja) => "\u{3053}\u{306e}\u{30a2}\u{30d7}\u{30ea}\u{306b}\u{3064}\u{3044}\u{3066}",
        (ChromeKey::About, AppLocale::Ko) => "\u{c815}\u{bcf4}",
        (ChromeKey::About, AppLocale::Zh) => "\u{5173}\u{4e8e}",
    }
}

/// Top-bar locale selector ComboBox (ASCII short badge, full native name in popup).
/// Returns `true` when the user picks a different locale.
pub fn locale_selector(ui: &mut egui::Ui, id_salt: &str, locale: &mut AppLocale) -> bool {
    let before = *locale;
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(locale.short_badge())
        .width(56.0)
        .show_ui(ui, |ui| {
            for &loc in AppLocale::all() {
                let label = format!("{}  {}", loc.short_badge(), loc.display_name());
                let _ = ui.selectable_value(locale, loc, label);
            }
        });
    *locale != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_seven_locales_roundtrip_and_translate_every_key() {
        assert_eq!(AppLocale::all().len(), 7);
        for &loc in AppLocale::all() {
            assert!(!loc.code().is_empty());
            assert!(!loc.display_name().is_empty());
            assert!(!loc.short_badge().is_empty());
            assert_eq!(AppLocale::from_code(loc.code()), loc);
            for &key in &ChromeKey::ALL {
                assert!(!t(key, loc).is_empty(), "{key:?} empty for {loc:?}");
            }
        }
        assert_eq!(AppLocale::from_code("de-AT"), AppLocale::De);
        assert_eq!(AppLocale::from_code("zh_CN"), AppLocale::Zh);
        assert_eq!(AppLocale::from_code("unknown"), AppLocale::En);
    }
}
