use slint::Color;
use crate::settings::config::LauncherConfig;

pub struct ThemePalette {
    pub is_dark: bool,
    pub canvas: Color,
    pub sidebar: Color,
    pub surface: Color,
    pub surface_subtle: Color,
    pub surface_hover: Color,
    pub border: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_soft: Color,
    pub accent_fg: Color,
}

fn parse_hex(hex: &str, fallback: Color) -> Color {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[0..2], 16),
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
        ) {
            return Color::from_rgb_u8(r, g, b);
        }
    }
    fallback
}

impl ThemePalette {
    pub fn from_config(cfg: &LauncherConfig) -> Self {
        let is_dark = cfg.theme_mode != "light";
        let accent = parse_hex(&cfg.accent_color, Color::from_rgb_u8(16, 185, 129));
        let accent_hover = accent.brighter(0.14);
        let accent_soft = Color::from_argb_u8(42, accent.red(), accent.green(), accent.blue());

        if is_dark {
            Self {
                is_dark: true,
                canvas: Color::from_rgb_u8(11, 14, 17),
                sidebar: Color::from_rgb_u8(15, 19, 24),
                surface: Color::from_rgb_u8(19, 24, 30),
                surface_subtle: Color::from_rgb_u8(25, 32, 40),
                surface_hover: Color::from_rgb_u8(33, 42, 52),
                border: Color::from_rgb_u8(39, 50, 63),
                text_primary: Color::from_rgb_u8(241, 245, 249),
                text_secondary: Color::from_rgb_u8(161, 176, 194),
                accent,
                accent_hover,
                accent_soft,
                accent_fg: Color::from_rgb_u8(5, 35, 25),
            }
        } else {
            Self {
                is_dark: false,
                canvas: Color::from_rgb_u8(244, 246, 247),
                sidebar: Color::from_rgb_u8(255, 255, 255),
                surface: Color::from_rgb_u8(255, 255, 255),
                surface_subtle: Color::from_rgb_u8(237, 240, 242),
                surface_hover: Color::from_rgb_u8(226, 232, 240),
                border: Color::from_rgb_u8(203, 213, 225),
                text_primary: Color::from_rgb_u8(15, 23, 32),
                text_secondary: Color::from_rgb_u8(71, 85, 105),
                accent,
                accent_hover,
                accent_soft,
                accent_fg: Color::from_rgb_u8(255, 255, 255),
            }
        }
    }
}
