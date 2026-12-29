//! Loads the bundled Japanese/Latin UI font for egui.
//!
//! egui's default fonts do not include Japanese glyphs, and system fallbacks
//! vary between Windows, macOS, and Linux (and some Windows variable fonts
//! resolve to their Thin default in egui). Bundling Noto Sans JP Regular gives
//! every platform the same balanced Latin + Japanese Regular weight while
//! keeping the application binary reasonably sized (~4.3 MiB).
//!
//! Noto Sans JP is licensed under the SIL Open Font License 1.1; see
//! `assets/fonts/NotoSansJP-LICENSE.txt` and `README.md` for attribution.

use eframe::egui;

pub const BUNDLED_FONT_NAME: &str = "noto_sans_jp";
pub const BUNDLED_FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/NotoSansJP-Regular.otf");

/// Builds font definitions with the bundled Noto Sans JP Regular face placed
/// first for proportional text so Latin and Japanese share the same weight and
/// spacing. It remains a Japanese fallback for monospace text after the
/// bundled monospace Latin face.
pub fn font_definitions() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        BUNDLED_FONT_NAME.to_string(),
        egui::FontData::from_static(BUNDLED_FONT_BYTES),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, BUNDLED_FONT_NAME.to_string());
    let mono = fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default();
    let insert_at = mono.len().min(1);
    mono.insert(insert_at, BUNDLED_FONT_NAME.to_string());
    fonts
}

/// Installs the bundled Japanese-capable UI font. Always succeeds.
pub fn install_japanese_font(ctx: &egui::Context) -> bool {
    ctx.set_fonts(font_definitions());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_font_is_present_and_valid() {
        assert!(BUNDLED_FONT_BYTES.len() > 1_000_000);
        assert!(
            BUNDLED_FONT_BYTES.starts_with(b"OTTO")
                || BUNDLED_FONT_BYTES.starts_with(b"\0\x01\0\0"),
            "bundled font should be an OpenType/TrueType font"
        );
    }

    #[test]
    fn bundled_font_is_first_for_latin_and_japanese() {
        let fonts = font_definitions();
        let proportional = &fonts.families[&egui::FontFamily::Proportional];
        assert_eq!(
            proportional.first().map(String::as_str),
            Some(BUNDLED_FONT_NAME)
        );
        assert!(fonts.font_data.contains_key(BUNDLED_FONT_NAME));
        // The default fallback fonts stay available for emoji and symbols.
        assert!(proportional.len() > 1);
        let monospace = &fonts.families[&egui::FontFamily::Monospace];
        assert!(monospace.iter().any(|name| name == BUNDLED_FONT_NAME));
    }
}
