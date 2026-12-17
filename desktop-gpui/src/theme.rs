//! Maps `desktop/src/kit/tokens.css` onto a GPUI Kit theme.
//!
//! The Kit owns the colours its own components read (`Theme`). Tokens the Kit has no slot for
//! (island surface, soft tones, the two-tier app background) live in [`Tokens`], a global the
//! frame modules read through [`Tokens::of`].

use std::borrow::Cow;

use gpui::{px, rgb, App, Global, Hsla};
use gpui_component::{Theme, ThemeMode};

/// Corner radii from `--radius-*-px`.
pub const RADIUS_ISLAND: f32 = 16.0;
pub const RADIUS_MD: f32 = 10.0;
pub const RADIUS_SM: f32 = 6.0;

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// Mirrors `color-mix(in srgb, var(--fg) N%, transparent)`.
fn wash(fg: Hsla, percent: f32) -> Hsla {
    fg.opacity(percent / 100.0)
}

pub struct Tokens {
    pub app_bg: Hsla,
    pub canvas_bg: Hsla,
    pub fg: Hsla,
    pub fg_muted: Hsla,
    pub fg_subtle: Hsla,
    pub icon_muted: Hsla,
    pub border_subtle: Hsla,
    pub fill_soft: Hsla,
    pub selected_wash: Hsla,
    pub status_info: Hsla,
    pub status_success: Hsla,
    pub status_warning: Hsla,
    pub tone_warning: Tone,
    pub tone_danger: Tone,
}

/// A soft badge tone: 14% hue tint plus a readable foreground.
#[derive(Clone, Copy)]
pub struct Tone {
    pub bg: Hsla,
    pub fg: Hsla,
}

impl Global for Tokens {}

impl Tokens {
    pub fn of(cx: &App) -> &Tokens {
        cx.global::<Tokens>()
    }

    fn light() -> Self {
        let fg = hex(0x1c1d20);
        Self {
            app_bg: hex(0xe5e7eb),
            canvas_bg: hex(0xffffff),
            fg,
            fg_muted: hex(0x52535a),
            fg_subtle: hex(0x63646e),
            icon_muted: hex(0x52535a),
            border_subtle: wash(fg, 9.0),
            fill_soft: wash(fg, 6.0),
            selected_wash: wash(fg, 11.0),
            status_info: hex(0x2a5ae1),
            status_success: hex(0x227537),
            status_warning: hex(0x8d5b29),
            tone_warning: Tone { bg: hex(0x8d5b29).opacity(0.14), fg: hex(0x7d5228) },
            tone_danger: Tone { bg: hex(0xb43d34).opacity(0.14), fg: hex(0x752822) },
        }
    }

    fn dark() -> Self {
        let fg = hex(0xf0f0f2);
        Self {
            app_bg: hex(0x020202),
            canvas_bg: hex(0x111111),
            fg,
            fg_muted: hex(0xa8a8ad),
            fg_subtle: hex(0x8f8f95),
            icon_muted: hex(0xa8a8ad),
            border_subtle: wash(fg, 9.0),
            fill_soft: wash(fg, 6.0),
            selected_wash: wash(fg, 11.0),
            status_info: hex(0x839ee9),
            status_success: hex(0x47b161),
            status_warning: hex(0xd88a3c),
            tone_warning: Tone { bg: hex(0xd88a3c).opacity(0.14), fg: hex(0xdc9c5d) },
            tone_danger: Tone { bg: hex(0xe57e76).opacity(0.14), fg: hex(0xf4b8b3) },
        }
    }
}

/// Inter and JetBrains Mono ship with the Electron client; the font files are read from there so the two
/// frames cannot drift apart.
pub fn load_fonts(cx: &mut App) {
    let fonts = [
        include_bytes!("../../desktop/src/kit/fonts/Inter-Regular.ttf").as_slice(),
        include_bytes!("../../desktop/src/kit/fonts/Inter-Medium.ttf").as_slice(),
        include_bytes!("../../desktop/src/kit/fonts/Inter-SemiBold.ttf").as_slice(),
        include_bytes!("../../desktop/src/kit/fonts/JetBrainsMono-Regular.ttf").as_slice(),
    ];
    cx.text_system().add_fonts(fonts.into_iter().map(Cow::Borrowed).collect()).expect("bundled Inter and JetBrains Mono fonts are valid");
}

/// Switches the Kit theme to `mode` and overlays the Fugue tokens on it.
pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    let t = if mode.is_dark() { Tokens::dark() } else { Tokens::light() };
    let action = t.fg;
    let action_fg = if mode.is_dark() { hex(0x111111) } else { hex(0xffffff) };
    let danger = if mode.is_dark() { hex(0xe57e76) } else { hex(0xb43d34) };
    Theme::update(cx, |theme| {
        theme.font_family = "Inter".into();
        theme.mono_font_family = "JetBrains Mono".into();
        theme.font_size = px(13.0);
        theme.radius = px(RADIUS_SM);
        theme.radius_lg = px(RADIUS_MD);

        theme.background = t.canvas_bg;
        theme.foreground = t.fg;
        theme.muted = t.fill_soft;
        theme.muted_foreground = t.fg_muted;
        theme.border = t.border_subtle;
        theme.input = t.fill_soft;
        theme.ring = t.fg;
        theme.caret = t.fg;
        theme.selection = t.selected_wash;

        theme.accent = wash(t.fg, 7.0);
        theme.accent_foreground = t.fg;
        theme.secondary = t.fill_soft;
        theme.secondary_hover = wash(t.fg, 10.0);
        theme.secondary_active = wash(t.fg, 14.0);
        theme.secondary_foreground = t.fg;
        theme.primary = action;
        theme.primary_foreground = action_fg;
        theme.danger = danger;
        theme.warning = t.status_warning;
        theme.success = t.status_success;
        theme.info = t.status_info;

        theme.title_bar = t.app_bg;
        theme.title_bar_border = Hsla::transparent_black();
        theme.sidebar = t.canvas_bg;
        theme.sidebar_border = t.border_subtle;
        theme.window_border = t.border_subtle;
        theme.list_hover = wash(t.fg, 7.0);
        theme.list_active = t.selected_wash;
    });
    cx.set_global(t);
}
