//! Colours from the design, for light and dark mode, and the system font.

use eframe::egui::{self, Color32};

use crate::classify::Tier;
use crate::model::Group;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Every colour the window uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub surface: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub track: Color32,
    pub safe_fill: Color32,
    pub review_fill: Color32,
    pub apps_fill: Color32,
    pub files_fill: Color32,
    pub other_fill: Color32,
    pub prot_a: Color32,
    pub prot_b: Color32,
    pub safe_text: Color32,
    pub review_text: Color32,
    pub apps_text: Color32,
    pub prot_text: Color32,
    pub safe_row: Color32,
    pub prot_row: Color32,
    /// The green "Move to Recycle Bin" button; white text on it in both modes.
    pub primary: Color32,
}

impl Palette {
    pub fn for_dark(dark: bool) -> Palette {
        let shared = Palette {
            bg: rgb(0xE9ECEA),
            panel: rgb(0xF6F7F5),
            surface: rgb(0xFFFFFF),
            ink: rgb(0x1C2326),
            muted: rgb(0x56615F),
            line: rgb(0xD3D9D6),
            track: rgb(0xEEF1EF),
            safe_fill: rgb(0x3E8A64),
            review_fill: rgb(0xE0A63A),
            apps_fill: rgb(0x33589E),
            files_fill: rgb(0x8A9592),
            other_fill: rgb(0xC9D0CD),
            prot_a: rgb(0x6E3F3F),
            prot_b: rgb(0x8E5959),
            safe_text: rgb(0x2E6B4D),
            review_text: rgb(0x8A5A0E),
            apps_text: rgb(0x33589E),
            prot_text: rgb(0x7A3F3F),
            safe_row: rgb(0xF3F8F5),
            prot_row: rgb(0xF7F1F1),
            primary: rgb(0x2E6B4D),
        };
        if !dark {
            return shared;
        }
        Palette {
            bg: rgb(0x1A2022),
            panel: rgb(0x212829),
            surface: rgb(0x283033),
            ink: rgb(0xE4E9E6),
            muted: rgb(0x9AA6A2),
            line: rgb(0x364144),
            track: rgb(0x364144),
            other_fill: rgb(0x59635F),
            safe_text: rgb(0x7CC79E),
            review_text: rgb(0xE8B85A),
            apps_text: rgb(0x93B1EE),
            prot_text: rgb(0xE3A0A0),
            safe_row: rgb(0x1F3329),
            prot_row: rgb(0x3A2628),
            ..shared
        }
    }

    pub fn group_fill(&self, g: Group) -> Color32 {
        match g {
            Group::Protected => self.prot_a,
            Group::Apps => self.apps_fill,
            Group::YourFiles => self.files_fill,
            Group::Review => self.review_fill,
            Group::Safe => self.safe_fill,
            Group::Other => self.other_fill,
            Group::Free => self.surface,
        }
    }

    pub fn tier_text(&self, t: Tier) -> Color32 {
        match t {
            Tier::Safe => self.safe_text,
            Tier::Review => self.review_text,
            Tier::UninstallOnly => self.apps_text,
            Tier::Protected => self.prot_text,
            Tier::Other => self.muted,
        }
    }

    /// Applies the palette to egui's own widgets.
    pub fn apply(&self, ctx: &egui::Context, dark: bool) {
        let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = self.bg;
        v.window_fill = self.surface;
        v.extreme_bg_color = self.surface;
        v.faint_bg_color = self.panel;
        v.override_text_color = Some(self.ink);
        v.window_stroke.color = self.line;
        v.widgets.noninteractive.bg_stroke.color = self.line;
        v.hyperlink_color = self.apps_text;
        ctx.set_visuals(v);
    }
}

/// Uses Windows' own Segoe UI: nothing bundled, nothing extra in the exe.
pub fn apply_fonts(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
        let fonts = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        for file in ["segoeui.ttf", "tahoma.ttf", "arial.ttf"] {
            if let Ok(bytes) = std::fs::read(format!("{fonts}\\Fonts\\{file}")) {
                ctx.add_font(FontInsert::new(
                    "system",
                    egui::FontData::from_owned(bytes),
                    vec![
                        InsertFontFamily { family: egui::FontFamily::Proportional, priority: FontPriority::Highest },
                        InsertFontFamily { family: egui::FontFamily::Monospace, priority: FontPriority::Lowest },
                    ],
                ));
                break;
            }
        }
    }
    #[cfg(not(windows))]
    let _ = ctx;
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;

    #[test]
    fn palettes_match_the_design() {
        assert_eq!(Palette::for_dark(false).bg, Color32::from_rgb(0xE9, 0xEC, 0xEA));
        assert_eq!(Palette::for_dark(true).bg, Color32::from_rgb(0x1A, 0x20, 0x22));
        assert_eq!(Palette::for_dark(true).safe_fill, Palette::for_dark(false).safe_fill);
    }
}
