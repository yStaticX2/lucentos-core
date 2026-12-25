//! Farbpaletten – dieselben Formeln wie `lucent-theme` im LucentOS-Vorbild.

use crate::canvas::{Color, Paint};
use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassMode {
    Liquid,
    Frosted,
    Tinted,
    Solid,
}

impl GlassMode {
    pub fn parse(s: &str) -> GlassMode {
        match s {
            "frosted" => GlassMode::Frosted,
            "tinted" => GlassMode::Tinted,
            "solid" => GlassMode::Solid,
            _ => GlassMode::Liquid,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            GlassMode::Liquid => "liquid",
            GlassMode::Frosted => "frosted",
            GlassMode::Tinted => "tinted",
            GlassMode::Solid => "solid",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            GlassMode::Liquid => "Liquid Glass",
            GlassMode::Frosted => "Milchglas",
            GlassMode::Tinted => "Getöntes Glas",
            GlassMode::Solid => "Massiv",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Palette {
    pub dark: bool,
    pub mode: GlassMode,
    pub accent: Color,
    pub tint: Color,
    pub fg: Color,
    pub text: Color,
    pub text_dim: Color,
    pub hover: Color,
    pub line: Color,
    pub card: Color,
    /// Glasfläche (Leiste)
    pub surface: Color,
    /// Dichtere Glasfläche (Suche, Menüs, Mitteilungen)
    pub surface_strong: Color,
    /// Glanzverlauf über der Glasfläche
    pub sheen: Paint,
    pub border: Color,
    pub glow: Color,
    pub active_bg: Color,
    /// Fensterhintergrund aktiv / inaktiv
    pub window: Color,
    pub window_inactive: Color,
    pub window_solid: Color,
    /// Unschärfe in Pixeln (0 = aus)
    pub blur: f32,
    /// Sättigung und Helligkeit des Hintergrunds hinter Glas
    pub vibrancy: f32,
    pub brightness: f32,
    /// Feines Korn (Milchglas)
    pub noise: f32,
    pub shadow: Color,
}

const WHITE: Color = Color::WHITE;

impl Palette {
    pub fn from_settings(s: &Settings) -> Palette {
        crate::pack::select(s);
        let dark = s.get("appearance.scheme") != "light";
        let mode = GlassMode::parse(s.get("glass.mode"));
        let i = (s.num("glass.intensity", 60.0) / 100.0).clamp(0.0, 1.0);
        let accent = Color::hex(s.get("appearance.accent")).unwrap_or(Color::rgb(10, 132, 255));
        let tint = Color::hex(s.get("glass.tint")).unwrap_or(Color::rgb(94, 92, 230));
        let blur_px = s.num("glass.blur", 30.0).clamp(0.0, 80.0);
        Palette::compute(dark, mode, i, accent, tint, blur_px, s.bool("glass.windows"))
    }

    pub fn compute(dark: bool, mode: GlassMode, i: f32, accent: Color, tint: Color, blur_px: f32, glass_windows: bool) -> Palette {
        let base = if dark { Color::rgb(24, 24, 28) } else { Color::rgb(246, 246, 250) };
        let fg = if dark { Color::rgb(245, 245, 247) } else { Color::rgb(28, 28, 30) };

        let (surf, alpha, sheen, border, glow, blur, win_active, vib, bright, noise) = match mode {
            GlassMode::Liquid => (
                base.mix(WHITE, if dark { 0.10 } else { 0.0 }),
                0.44 - 0.36 * i,
                Paint::VGradient(vec![
                    (0.0, WHITE.with_alpha(0.14 + 0.14 * i)),
                    (0.5, WHITE.with_alpha(0.03)),
                    (1.0, WHITE.with_alpha(0.07)),
                ]),
                WHITE.with_alpha(0.20 + 0.22 * i),
                WHITE.with_alpha(0.30 + 0.30 * i),
                blur_px,
                0.96 - 0.52 * i,
                1.45,
                1.05,
                0.012,
            ),
            GlassMode::Frosted => (
                base.mix(WHITE, if dark { 0.16 } else { 0.55 }),
                0.78 - 0.30 * i,
                Paint::VGradient(vec![(0.0, WHITE.with_alpha(0.10 + 0.06 * i)), (1.0, WHITE.with_alpha(0.02))]),
                WHITE.with_alpha(0.16 + 0.10 * i),
                WHITE.with_alpha(0.22 + 0.12 * i),
                blur_px * 1.4,
                0.96 - 0.36 * i,
                0.9,
                if dark { 1.12 } else { 1.18 },
                0.06,
            ),
            GlassMode::Tinted => {
                let surf = base.mix(tint, if dark { 0.55 } else { 0.35 });
                (
                    surf,
                    0.85 - 0.35 * i,
                    Paint::VGradient(vec![(0.0, surf.mix(WHITE, 0.18).with_alpha(0.30)), (1.0, surf.with_alpha(0.0))]),
                    tint.mix(WHITE, 0.35).with_alpha(0.45),
                    WHITE.with_alpha(0.18),
                    blur_px,
                    0.96 - 0.34 * i,
                    1.1,
                    0.85,
                    0.02,
                )
            }
            GlassMode::Solid => (
                if dark { base.mix(WHITE, 0.06) } else { base },
                0.97,
                Paint::Solid(Color::TRANSPARENT),
                fg.with_alpha(0.10),
                WHITE.with_alpha(if dark { 0.05 } else { 0.6 }),
                0.0,
                1.0,
                1.0,
                1.0,
                0.0,
            ),
        };

        let win_active = if glass_windows { win_active } else { 1.0 };
        // Inaktive Fenster treten etwas zurück: weniger durchsichtig
        let win_inactive = (win_active + if win_active < 1.0 { 0.08 } else { 0.0 }).min(1.0);
        let win_base = if dark { Color::rgb(28, 28, 32) } else { Color::rgb(250, 250, 252) };
        let win_base = if mode == GlassMode::Tinted { win_base.mix(tint, 0.12) } else { win_base };

        Palette {
            dark,
            mode,
            accent,
            tint,
            fg,
            text: fg,
            text_dim: fg.with_alpha(0.55),
            hover: fg.with_alpha(0.10),
            line: fg.with_alpha(0.08),
            card: fg.with_alpha(if dark { 0.06 } else { 0.04 }),
            surface: surf.with_alpha(alpha),
            surface_strong: surf.with_alpha((alpha + 0.18).min(0.97)),
            sheen,
            border,
            glow,
            active_bg: if mode == GlassMode::Tinted { WHITE.with_alpha(0.20) } else { accent.with_alpha(0.38) },
            window: win_base.with_alpha(win_active),
            window_inactive: win_base.with_alpha(win_inactive),
            window_solid: win_base,
            blur,
            vibrancy: vib,
            brightness: bright,
            noise,
            shadow: Color::BLACK.with_alpha(if dark { 0.45 } else { 0.22 }),
        }
    }
}
