//! Maps `desktop/src/kit/tokens.css` onto a GPUI Kit theme.
//!
//! The Kit owns the colours its own components read (`Theme`). Tokens the Kit has no slot for
//! (island surface, soft tones, the two-tier app background) live in [`Tokens`], a global the
//! frame modules read through [`Tokens::of`].

use std::sync::Arc;
use std::time::Duration;

use crate::code_colors::install_code_colors;
use crate::px;
use gpui::{rgb, App, Global, Hsla};
use gpui_component::input::CursorBlink;
use gpui_component::scroll::ScrollbarMode;
use gpui_component::{Theme, ThemeMode};

/// Alpha of a soft tone's tint (`--tone-bg` in tokens.css).
const TONE_ALPHA: f32 = 0.14;

/// Corner radii from `--radius-*-px`.
pub const RADIUS_ISLAND: f32 = 12.0;
pub const RADIUS_MD: f32 = 10.0;
pub const RADIUS_SM: f32 = 6.0;
/// A card inside a slot.
pub const RADIUS_CARD: f32 = 12.0;
/// Every input, button and select. Inside a 12 px card with 16 px padding the gap is wider than the radius,
/// so the corners need no further reduction; 8 px reads as one family with the card and the 12 px island.
pub const RADIUS_CONTROL: f32 = 8.0;
/// A panel that grows out of a control of the composer (FUG-607): its rows use `RADIUS_CONTROL`, concentric with it.
pub const RADIUS_PANEL: f32 = 14.0;
/// A list row or a small inset box (a session row, the CLI output box).
pub const RADIUS_ROW: f32 = 8.0;

/// The tallest a long text box (a proposal's plan) grows before it scrolls.
pub const SCROLL_MAX_TEXT: f32 = 240.0;
/// The tallest a short pick list (saved secrets) grows before it scrolls.
pub const SCROLL_MAX_LIST: f32 = 180.0;
/// Strip a horizontal scroll area keeps free under its last line for the overlaid scrollbar: the Kit scrollbar's thumb is 6 px
/// wide with a 4 px inset from the edge, so 10 px keeps it clear of the text. The bar overlays, so the area's height is the same
/// whether or not it overflows.
pub const H_SCROLL_BAR_H: f32 = 10.0;
/// The gap between a line and the line of detail right under it.
pub const GAP_TIGHT: f32 = 2.0;

/// The height of a list row (a session in the sidebar). It is the row's own size, separate from the control scale
/// (`CONTROL_H`, `CONTROL_H_COMPACT`): a row is not a control, and a row of two lines grows past it.
pub const ROW_H: f32 = 32.0;
/// The height of a row of the data grid (FUG-453), and of its header with and without a type line.
pub const GRID_ROW_H: f32 = 28.0;
pub const GRID_HEADER_H: f32 = 30.0;
pub const GRID_HEADER_TYPED_H: f32 = 40.0;
/// The least width of the data grid's frozen column of row numbers.
pub const GRID_NUMBER_W: f32 = 56.0;
/// The padding at each side of a list row.
pub const ROW_PAD: f32 = 8.0;
/// How much further in a tree row stands than the row it belongs to, where its mark does not already say so.
pub const TREE_STEP: f32 = 8.0;
/// The side of a button inside a list row, smaller than a control so that it does not make the row taller.
pub const ROW_BUTTON: f32 = 24.0;

/// The text scale of the frame: captions and status lines, secondary text and headings of a list, body text.
pub const TEXT_CAPTION: f32 = 11.0;
/// A count inside an avatar-sized circle: "+99" has to fit in 20 px.
pub const TEXT_COUNT: f32 = 9.5;
pub const TEXT_SM: f32 = 12.0;
pub const TEXT_BODY: f32 = 13.0;
/// The one large figure of a panel.
pub const TEXT_DISPLAY: f32 = 22.0;

const _: () = assert!(RADIUS_CONTROL < RADIUS_CARD && RADIUS_CARD <= RADIUS_ISLAND);

/// The series colours of a diagram in the dark theme (FUG-701), as red, green and blue: the drawing library's are
/// pastels, on which light labels cannot be read. The light theme keeps the library's.
pub const DIAGRAM_SERIES: [[u8; 3]; 10] = [
    [0x3f, 0x6f, 0xb5],
    [0x4f, 0x7f, 0x3a],
    [0x8a, 0x6a, 0x1f],
    [0xa8, 0x4a, 0x4a],
    [0x2f, 0x7a, 0x93],
    [0x2f, 0x7a, 0x5f],
    [0xa6, 0x5a, 0x36],
    [0x6e, 0x4f, 0x9e],
    [0x9e, 0x4f, 0x86],
    [0x3d, 0x7d, 0x62],
];
/// The text of a diagram's tag, on its pale yellow box in either theme.
pub const DIAGRAM_TAG_TEXT: [u8; 3] = [0x33, 0x33, 0x33];

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// Mirrors `color-mix(in srgb, var(--fg) N%, transparent)`.
fn wash(fg: Hsla, percent: f32) -> Hsla {
    fg.opacity(percent / 100.0)
}

#[derive(Clone)]
pub struct Tokens {
    pub app_bg: Hsla,
    pub canvas_bg: Hsla,
    /// `--surface-base`: the card surface inside a slot.
    pub surface_base: Hsla,
    pub fg: Hsla,
    pub fg_muted: Hsla,
    pub fg_subtle: Hsla,
    /// The Fugue mark: Ink on a light surface, Paper on a dark one, the two colours of `brand/README.md`.
    pub brand: Hsla,
    pub icon_muted: Hsla,
    pub border_subtle: Hsla,
    /// The scrim behind a modal overlay: the page stays readable, the overlay clearly in front.
    pub scrim: Hsla,
    /// The colour of a floating surface's drop shadow.
    pub shadow: Hsla,
    pub fill_soft: Hsla,
    /// The composer's box and what stands in its language (held prompts, attached files): a fill alone, no border.
    pub composer_fill: Hsla,
    /// Hover and open on the composer's controls, and a greyed primary button.
    pub composer_hover: Hsla,
    /// A panel's fill, one step above the composer's box (FUG-607), and the wash of its rows.
    pub panel_fill: Hsla,
    pub panel_hover: Hsla,
    pub selected_wash: Hsla,
    /// The highlight behind selected text, in a transcript and in a field (FUG-610): opaque, so it reads the same on
    /// the canvas, a code block and a bubble, with every text colour at least 4.5:1 on it.
    pub selection: Hsla,
    pub status_info: Hsla,
    pub status_success: Hsla,
    pub status_warning: Hsla,
    pub status_danger: Hsla,
    pub tone_neutral: Tone,
    pub tone_info: Tone,
    pub tone_success: Tone,
    pub tone_warning: Tone,
    pub tone_danger: Tone,
    /// Background of an added diff line: the success colour at the tone alpha.
    pub diff_add_bg: Hsla,
    /// Border of a pill: none, the tint alone carries the shape.
    pub pill_border: Hsla,
    /// Semantic ANSI terminal foreground palette (indices 1..=8: black/bright-black, red, green, yellow, blue,
    /// magenta, cyan, white). Index 1 is tuned for >= 4.5:1 contrast on both Dark and Light surfaces.
    pub ansi: [Hsla; 8],
    /// The text of a data grid's cell by what it is (FUG-453).
    pub cell: CellColors,
}

/// The colours of a data grid's cells. No tone tells its meaning by colour alone: see `CellTone`.
#[derive(Clone, Copy)]
pub struct CellColors {
    pub normal: Hsla,
    pub null: Hsla,
    pub empty: Hsla,
    pub number: Hsla,
    pub muted: Hsla,
    pub error: Hsla,
    /// The border of the pill that NULL and empty are written in.
    pub pill: Hsla,
    /// The fill of selected cells while the grid has the keyboard.
    pub selected: Hsla,
    /// The ring of the cell or header the keyboard stands on, clear on the selected fill.
    pub ring: Hsla,
}

/// A soft badge tone: 14% hue tint plus a readable foreground.
#[derive(Clone, Copy)]
pub struct Tone {
    pub bg: Hsla,
    pub fg: Hsla,
}

/// How a gauge or a status reads: the colour is the token of that level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Success,
    Warning,
    Danger,
}

impl Global for Tokens {}

impl Tokens {
    pub fn of(cx: &App) -> &Tokens {
        cx.global::<Tokens>()
    }

    /// The ring of the row the keyboard stands on: the focus colour of the controls (`ring` in the Kit theme).
    pub fn row_cursor(&self) -> Hsla {
        self.status_info.opacity(0.7)
    }

    /// A merged pull request: the purple of the terminal palette, which holds 4.5:1 on both surfaces.
    pub fn merged(&self) -> Hsla {
        self.ansi[5]
    }

    /// `merged` as a badge tone, for a state that is none of the four statuses.
    pub fn tone_merged(&self) -> Tone {
        Tone { bg: self.merged().opacity(TONE_ALPHA), fg: self.merged() }
    }

    pub fn level(&self, level: Level) -> Hsla {
        match level {
            Level::Success => self.status_success,
            Level::Warning => self.status_warning,
            Level::Danger => self.status_danger,
        }
    }

    /// The colour of the `index`th part of a split bar: distinct hues, then grey for whatever is past them.
    pub fn category(&self, index: usize) -> Hsla {
        const ORDER: [usize; 6] = [4, 2, 3, 1, 5, 6];
        self.ansi[ORDER.get(index).copied().unwrap_or(0)]
    }

    /// Foreground color for `TranscriptTerminalSpan.fg` (0 = default, 1..=8 = ANSI palette).
    pub fn ansi_fg(&self, index: u32) -> Hsla {
        match index {
            1..=8 => self.ansi[(index - 1) as usize],
            _ => self.fg,
        }
    }

    fn light() -> Self {
        let fg = hex(0x1c1d20);
        let (muted, error) = (hex(0x52535a), hex(0x9a2f28));
        let (pill, selected, ring) = (hex(0x6e6f78), hex(0x2a5ae1).opacity(0.16), hex(0x2a5ae1));
        Self {
            cell: CellColors { normal: fg, null: muted, empty: muted, number: fg, muted, error, pill, selected, ring },
            app_bg: hex(0xe5e7eb),
            canvas_bg: hex(0xffffff),
            surface_base: hex(0xf7f8fa),
            fg,
            fg_muted: hex(0x52535a),
            fg_subtle: hex(0x61626c),
            brand: hex(0x111111),
            icon_muted: hex(0x52535a),
            border_subtle: wash(fg, 9.0),
            scrim: hex(0x000000).opacity(0.10),
            shadow: hex(0x000000).opacity(0.14),
            fill_soft: wash(fg, 6.0),
            composer_fill: hex(0xf0f1f4),
            composer_hover: hex(0xe2e3e8),
            panel_fill: hex(0xe9eaee),
            panel_hover: hex(0xd9dbe1),
            selected_wash: wash(fg, 11.0),
            selection: hex(0xd2e7ff),
            status_info: hex(0x2a5ae1),
            status_success: hex(0x227537),
            status_warning: hex(0x8d5b29),
            status_danger: hex(0xb43d34),
            tone_neutral: Tone { bg: wash(fg, 6.0), fg: hex(0x52535a) },
            tone_info: Tone { bg: hex(0x2a5ae1).opacity(TONE_ALPHA), fg: hex(0x2851c6) },
            tone_success: Tone { bg: hex(0x227537).opacity(TONE_ALPHA), fg: hex(0x216934) },
            tone_warning: Tone { bg: hex(0x8d5b29).opacity(TONE_ALPHA), fg: hex(0x7d5228) },
            tone_danger: Tone { bg: hex(0xb43d34).opacity(TONE_ALPHA), fg: hex(0x752822) },
            diff_add_bg: hex(0x227537).opacity(TONE_ALPHA),
            pill_border: Hsla::transparent_black(),
            ansi: [hex(0x52535a), hex(0xb43d34), hex(0x227537), hex(0x8d5b29), hex(0x2a5ae1), hex(0x7d3ca8), hex(0x0e707a), hex(0x3a3b42)],
        }
    }

    fn dark() -> Self {
        let fg = hex(0xf0f0f2);
        let (muted, error) = (hex(0xa8a8ad), hex(0xf0a099));
        let (pill, selected, ring) = (hex(0x85868e), hex(0x839ee9).opacity(0.16), hex(0x839ee9));
        Self {
            cell: CellColors { normal: fg, null: muted, empty: muted, number: fg, muted, error, pill, selected, ring },
            app_bg: hex(0x020202),
            canvas_bg: hex(0x111111),
            surface_base: hex(0x171717),
            fg,
            fg_muted: hex(0xa8a8ad),
            fg_subtle: hex(0x96969c),
            brand: fg,
            icon_muted: hex(0xa8a8ad),
            border_subtle: wash(fg, 9.0),
            scrim: hex(0x000000).opacity(0.40),
            shadow: hex(0x000000).opacity(0.40),
            fill_soft: wash(fg, 6.0),
            composer_fill: hex(0x212122),
            composer_hover: hex(0x2e2e30),
            panel_fill: hex(0x29292b),
            panel_hover: hex(0x38383b),
            selected_wash: wash(fg, 11.0),
            selection: hex(0x142d5e),
            status_info: hex(0x839ee9),
            status_success: hex(0x47b161),
            status_warning: hex(0xd88a3c),
            status_danger: hex(0xe57e76),
            tone_neutral: Tone { bg: wash(fg, 6.0), fg: hex(0xa8a8ad) },
            tone_info: Tone { bg: hex(0x839ee9).opacity(TONE_ALPHA), fg: hex(0x91a9ea) },
            tone_success: Tone { bg: hex(0x47b161).opacity(TONE_ALPHA), fg: hex(0x62bb78) },
            tone_warning: Tone { bg: hex(0xd88a3c).opacity(TONE_ALPHA), fg: hex(0xdc9c5d) },
            tone_danger: Tone { bg: hex(0xe57e76).opacity(TONE_ALPHA), fg: hex(0xf4b8b3) },
            diff_add_bg: hex(0x47b161).opacity(TONE_ALPHA),
            pill_border: Hsla::transparent_black(),
            ansi: [hex(0x9a9aa2), hex(0xe57e76), hex(0x47b161), hex(0xd88a3c), hex(0x839ee9), hex(0xc58be6), hex(0x4fb3be), hex(0xf0f0f2)],
        }
    }
}

/// Every blink of the caret draws the window again, and the Kit's default never stops. The caret therefore stops
/// blinking, and stays visible, once it has been left alone this long: an idle window draws nothing (FUG-662).
const CARET_BLINK: CursorBlink = CursorBlink::blinking(Duration::from_millis(500)).with_idle_timeout(Duration::from_secs(10));

/// Switches the Kit theme to `mode` and overlays the Fugue tokens on it.
pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    let t = if mode.is_dark() { Tokens::dark() } else { Tokens::light() };
    let action = t.status_info;
    let action_fg = if mode.is_dark() { hex(0x111111) } else { hex(0xffffff) };
    let danger = if mode.is_dark() { hex(0xe57e76) } else { hex(0xb43d34) };
    Theme::update(cx, |theme| {
        theme.font_family = "Inter".into();
        theme.mono_font_family = "JetBrains Mono".into();
        theme.font_size = px(TEXT_BODY);
        theme.mono_font_size = px(TEXT_BODY);
        // A box cut at its height must show it: the bar stays visible at rest (see `scroll_y`).
        theme.scrollbar_mode = ScrollbarMode::Always;
        theme.cursor_blink = CARET_BLINK;
        theme.radius = px(RADIUS_CONTROL);
        theme.radius_lg = px(RADIUS_CARD);

        theme.background = t.canvas_bg;
        theme.foreground = t.fg;
        theme.muted = t.fill_soft;
        theme.muted_foreground = t.fg_muted;
        theme.border = t.border_subtle;
        theme.input = t.fill_soft;
        // A soft blue ring (the macOS focus colour) instead of the foreground: the Kit tints the border with it
        // and adds a faint halo, so focus reads as a glow, not a heavy box.
        theme.ring = t.row_cursor();
        theme.caret = t.fg;
        theme.selection = t.selection;

        theme.accent = wash(t.fg, 7.0);
        theme.accent_foreground = t.fg;
        theme.secondary = t.fill_soft;
        // Seen on the canvas and on a card alike: the Kit's own is lost on a card in the light theme.
        theme.skeleton = wash(t.fg, 10.0);
        theme.secondary_hover = wash(t.fg, 10.0);
        theme.secondary_active = wash(t.fg, 14.0);
        theme.secondary_foreground = t.fg;
        theme.primary = action;
        theme.primary_foreground = action_fg;
        theme.danger = danger;
        // The Kit's own red on its pale red button is under 4.5:1 in light.
        theme.button_danger_foreground = t.tone_danger.fg;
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
        theme.overlay = t.scrim;

        // The code view lies on the slot itself. A gutter or a current line in another fill is a square block inside
        // the slot's round corners.
        let mut highlight = (*theme.highlight_theme).clone();
        highlight.style.editor_background = Some(t.canvas_bg);
        highlight.style.editor_gutter_background = Some(t.canvas_bg);
        highlight.style.editor_active_line = Some(Hsla::transparent_black());
        theme.highlight_theme = Arc::new(highlight);
    });
    install_code_colors(cx);
    cx.set_global(t);
}
