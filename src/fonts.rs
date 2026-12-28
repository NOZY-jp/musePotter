//! Loads a Japanese-capable system font for egui.
//!
//! egui's bundled default fonts do not include Japanese glyphs. Loading the
//! platform's font keeps the package small while making Japanese UI readable.

use std::path::PathBuf;

use eframe::egui;

pub fn candidate_font_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let fonts = windir.join("Fonts");
        for name in [
            "NotoSansJP-VF.ttf",
            "YuGothM.ttc",
            "meiryo.ttc",
            "msgothic.ttc",
            "yumin.ttf",
        ] {
            paths.push(fonts.join(name));
        }
    }
    #[cfg(target_os = "macos")]
    {
        for path in [
            "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/Library/Fonts/Arial Unicode.ttf",
        ] {
            paths.push(PathBuf::from(path));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for path in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansJP-Regular.ttf",
            "/usr/share/fonts/truetype/ipafont-gothic/ipag.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ] {
            paths.push(PathBuf::from(path));
        }
    }
    paths
}

fn load_font_bytes() -> Option<Vec<u8>> {
    candidate_font_paths()
        .into_iter()
        .find_map(|path| std::fs::read(path).ok())
}

/// Installs a Japanese-capable fallback font. Returns whether one was found.
pub fn install_japanese_font(ctx: &egui::Context) -> bool {
    let Some(bytes) = load_font_bytes() else {
        return false;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("japanese".to_string(), egui::FontData::from_owned(bytes));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("japanese".to_string());
    }
    ctx.set_fonts(fonts);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_platform_candidates() {
        assert!(!candidate_font_paths().is_empty());
    }
}
