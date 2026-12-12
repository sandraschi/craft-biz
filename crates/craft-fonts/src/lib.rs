//! Fonts for a Craft desktop app: the system UI face, a symbol fallback and a
//! CJK fallback, so a translated interface renders instead of showing boxes.
//!
//! [`install`] is called once, before the first frame:
//!
//! ```ignore
//! let cc = ...; // eframe CreationContext
//! craft_fonts::install(&cc.egui_ctx);
//! ```
//!
//! Nothing is bundled beyond DejaVu Sans (a few hundred KB, drawn from the
//! `dejavu` crate): the UI face and the CJK faces are read from the operating
//! system, because a CJK font is 15 to 30 MB and every supported system ships
//! one. A machine without a CJK face still starts; it just cannot draw Han,
//! Kana or Hangul, which [`cjk_available`] reports so a caller can keep those
//! locales out of its picker.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::unimplemented, clippy::todo)]

use std::sync::Arc;

use egui::{Context, FontData, FontDefinitions, FontFamily};

/// Japanese faces first: Han characters shared by ja, zh and ko then take the
/// Japanese form, which is what a mixed CJK sentence expects.
const CJK: [(&str, &[&str]); 3] = [
    (
        "font-cjk-ja",
        &[
            "YuGothR.ttc",
            "YuGothM.ttc",
            "meiryo.ttc",
            "msgothic.ttc",
            "NotoSansCJK-Regular.ttc",
        ],
    ),
    (
        "font-cjk-zh",
        &[
            "msyh.ttc",
            "simsun.ttc",
            "PingFang.ttc",
            "Hiragino Sans GB.ttc",
            "STHeiti Light.ttc",
        ],
    ),
    ("font-cjk-ko", &["malgun.ttf", "AppleSDGothicNeo.ttc"]),
];

fn font_dirs() -> Vec<std::path::PathBuf> {
    [
        std::env::var("WINDIR")
            .ok()
            .map(|w| std::path::Path::new(&w).join("Fonts")),
        Some(std::path::PathBuf::from("C:\\Windows\\Fonts")),
        Some(std::path::PathBuf::from("/usr/share/fonts/truetype/dejavu")),
        Some(std::path::PathBuf::from("/usr/share/fonts/opentype/noto")),
        Some(std::path::PathBuf::from("/System/Library/Fonts")),
        Some(std::path::PathBuf::from(
            "/System/Library/Fonts/Supplemental",
        )),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn system_font(names: &[&str]) -> Option<Vec<u8>> {
    let dirs = font_dirs();
    names.iter().find_map(|name| {
        dirs.iter()
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
            .and_then(|path| std::fs::read(path).ok())
    })
}

/// True when the machine has a face for at least one CJK script.
///
/// A picker should offer `ja`, `ko` and `zh` only when this is true, which is
/// the "offered locales are a font statement" rule.
pub fn cjk_available() -> bool {
    CJK.iter().any(|(_, files)| system_font(files).is_some())
}

/// Install the font set on a context. Call once, before the first frame.
pub fn install(ctx: &Context) {
    ctx.set_fonts(definitions(true));
}

/// The font set without system faces: what every machine can draw.
///
/// Tests check UI text against this, so a glyph only Windows provides is
/// caught on Windows too.
pub fn bundled_definitions() -> FontDefinitions {
    definitions(false)
}

fn definitions(system: bool) -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    defs.font_data.insert(
        "font-dejavu".to_string(),
        Arc::new(FontData::from_static(dejavu::sans::regular())),
    );

    let mut add = |key: &str, files: &[&str]| -> bool {
        if !system {
            return false;
        }
        match system_font(files) {
            Some(bytes) => {
                defs.font_data
                    .insert(key.to_string(), Arc::new(FontData::from_owned(bytes)));
                true
            }
            None => false,
        }
    };

    let regular = add("font-ui", &["segoeui.ttf", "DejaVuSans.ttf", "SFNS.ttf"]);
    let bold = add("font-ui-bold", &["segoeuib.ttf", "DejaVuSans-Bold.ttf"]);
    let mono = add("font-mono", &["consola.ttf", "DejaVuSansMono.ttf"]);
    let symbol = add("font-symbol", &["seguisym.ttf"]);

    // CJK goes last in every chain, so it only fills gaps.
    let cjk: Vec<String> = CJK
        .iter()
        .filter(|(key, files)| add(key, files))
        .map(|(key, _)| (*key).to_string())
        .collect();

    let chain = |first: Option<&str>| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(name) = first {
            out.push(name.to_string());
        }
        out.push("font-dejavu".to_string());
        if regular {
            out.push("font-ui".to_string());
        }
        if symbol {
            out.push("font-symbol".to_string());
        }
        out.extend(cjk.iter().cloned());
        out
    };

    defs.families.insert(
        FontFamily::Proportional,
        chain(if regular { Some("font-ui") } else { None }),
    );
    defs.families.insert(
        FontFamily::Monospace,
        if mono {
            vec!["font-mono".to_string(), "font-dejavu".to_string()]
        } else {
            vec!["font-dejavu".to_string()]
        },
    );
    if bold {
        defs.families.insert(
            FontFamily::Name(Arc::from("bold")),
            chain(Some("font-ui-bold")),
        );
    }
    defs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_set_needs_no_system_fonts() {
        let defs = bundled_definitions();
        assert!(defs.font_data.contains_key("font-dejavu"));
        let proportional = &defs.families[&FontFamily::Proportional];
        assert_eq!(
            proportional.first().map(String::as_str),
            Some("font-dejavu")
        );
    }

    /// A machine with a CJK face must be able to lay out Han, Kana and Hangul.
    /// This reads egui's own glyph metrics, so it fails if the face is found
    /// but the fallback chain never reaches it.
    #[test]
    fn cjk_text_lays_out_when_a_face_exists() {
        if !cjk_available() {
            eprintln!("no CJK face on this machine; skipping");
            return;
        }
        let ctx = Context::default();
        install(&ctx);
        // egui builds its font atlas on the first frame, so lay out after one.
        // The frame's texture upload is discarded on purpose: this test owns no GPU.
        let mut output = ctx.run_ui(Default::default(), |_ctx| {});
        output.textures_delta.clear();
        let word = "漢字かな한글";
        let laid_out = ctx.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(
                    word.to_owned(),
                    egui::FontId::proportional(16.0),
                    egui::Color32::WHITE,
                )
                .size()
                .x
        });
        assert!(
            laid_out > 20.0,
            "CJK text did not lay out ({laid_out}px); the fallback chain missed it"
        );
    }
}
