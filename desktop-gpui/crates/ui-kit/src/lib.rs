//! The Fugue GPUI Kit layer: the theme tokens, the bundled fonts and the shared widgets.
//!
//! Purpose: the one place that holds colour values, plus the builders every module draws with.
//! Owner: the Kit layer (FUG-389).
//! Callers: `fugue-module-session`, `fugue-module-accounts`, `fugue-module-vault`, `fugue-module-settings`, `fugue-app`.

mod appear;
mod attachment;
mod banner;
mod chips;
mod composer;
mod controls;
mod fonts;
mod glide;
mod h_scroll;
mod morph;
mod motion;
mod reveal;
mod rows;
mod scale;
mod scroll;
mod section;
mod tabs;
mod text_lines;
mod theme;
mod widgets;

pub use appear::{appear, delayed, fade_alpha, fade_time, waiting, waiting_rows, Delayed};
pub use attachment::{attachment_chip, middle, size_label, ChipFace, ATTACHMENT_CHIP_W, ATTACHMENT_GAP, ATTACHMENT_STRIP_MAX_H};
pub use banner::{Banner, BannerTone};
pub use chips::{list_row, menu_row, option_row, sliding_segments, MenuRow, Segment, SEGMENT_H, SEGMENT_INSET};
pub use composer::{
    action_row, composer_button, composer_primary, quiet_chip, ActionMark, COMPOSER_BELOW_GAP, COMPOSER_BELOW_H, COMPOSER_BUTTON,
    COMPOSER_CHIP_H, COMPOSER_PAD, RADIUS_COMPOSER,
};
pub use controls::{
    button, checkbox, icon_button, labeled_icon_button, search_input, select, switch, text_input, textarea, ButtonKind, ControlSize,
    CONTROL_H, CONTROL_H_COMPACT,
};
pub use fonts::load_fonts;
pub use glide::{glide, Glide};
pub use h_scroll::{h_scroll, HScroll};
pub use morph::{ease_in_out, morph_bounds, ramp, Flight, Morph};
pub use motion::{activity_dots, fade_in};
pub use reveal::{content_alpha, fold, shape_at, surface_alpha, Held, Retained, Tween};
pub use rows::{
    hover_caption, icon_slot, pressable, running_dot, status_dot, tabular_figures, ACTION_REST_OPACITY, COLUMN, COMPOSER_GAP,
    COMPOSER_MAX_W, GAP_MESSAGE, GAP_QUIET, GAP_THOUGHT, GUTTER, LINE_BODY, LINE_CAPTION, LINE_QUIET, LINE_SM,
};
pub use scale::{px, scale, screen_px, set_scale};
pub use scroll::{centered_scroll, scroll_y, scrollbar_for};
pub use section::{EmptyState, SectionCard, SettingRow};
pub use tabs::{SegmentedTabs, TabItem, ToolbarTabs, TOOLBAR_TAB_MIN_H};
pub use text_lines::wrapped_lines;
pub use theme::{
    apply, Level, Tokens, Tone, GAP_TIGHT, H_SCROLL_BAR_H, RADIUS_CARD, RADIUS_CONTROL, RADIUS_ISLAND, RADIUS_MD, RADIUS_ROW, RADIUS_SM,
    ROW_H, SCROLL_MAX_LIST, SCROLL_MAX_TEXT, TEXT_BODY, TEXT_CAPTION, TEXT_SM,
};
pub use widgets::{button_glyph, gauge, island, lucide, no_click, panel_card, pill, pill_with_icon, ring, spinner, ICON_MD, ICON_SM};
