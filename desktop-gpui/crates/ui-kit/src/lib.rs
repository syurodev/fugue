//! The Fugue GPUI Kit layer: the theme tokens, the bundled fonts and the shared widgets.
//!
//! Purpose: the one place that holds colour values, plus the builders every module draws with.
//! Owner: the Kit layer (FUG-389).
//! Callers: `fugue-module-session`, `fugue-module-accounts`, `fugue-module-vault`, `fugue-module-settings`, `fugue-module-database`, `fugue-app`.

mod appear;
mod arriving;
mod attachment;
mod banner;
mod brand;
mod change_table;
mod checklist;
mod clipboard;
mod closable_tabs;
mod code_asked;
mod code_bars;
mod code_bounds;
mod code_colors;
mod code_cut;
mod code_file;
mod code_folds;
mod code_html;
mod code_jump;
mod code_language;
mod code_layer;
mod code_long;
mod code_open;
mod code_parse;
mod code_remote;
mod code_rows;
mod code_spans;
mod code_view;
mod code_wire;
mod composer;
mod context_menu;
mod controls;
mod data_grid;
mod data_grid_api;
mod data_grid_body;
#[cfg(test)]
mod data_grid_colour_tests;
mod data_grid_header;
mod data_grid_input;
mod data_grid_keys;
mod data_grid_layout;
mod data_grid_model;
mod data_grid_rows;
mod data_grid_scroll;
mod data_grid_select;
mod data_grid_source;
mod data_grid_states;
mod data_grid_text;
mod data_grid_widths;
mod dialog;
mod dialog_rules;
mod dialog_view;
mod dialogs;
mod draw_end;
mod field_note;
mod fonts;
mod form;
mod glide;
mod grammars;
mod grouped_rows;
mod grow;
mod guess;
mod h_scroll;
mod languages;
mod lightbox;
mod list_model;
mod live_menu;
mod measure;
mod measured_column;
mod menu_model;
mod module_switch;
mod morph;
mod motion;
mod new_slot;
mod one_line;
mod overlays;
mod panel;
mod path_field;
mod plain_text;
mod reveal;
mod rows;
mod scale;
mod scroll;
mod section;
mod spring;
mod state_change;
mod step_slider;
mod swatch;
mod system_open;
mod tab_bar;
mod tab_face;
mod tab_model;
mod tabs;
#[cfg(any(test, feature = "test-support"))]
mod test_hooks;
mod text_lines;
mod theme;
mod timing;
mod travel;
mod unfold;
mod virtual_list;
mod virtual_list_row;
mod virtual_list_sticky;
mod way_back;
mod widgets;
mod working_text;

pub use appear::{appear, delayed, fade_alpha, fade_time, waiting, waiting_rows, Delayed, Reveal};
pub use arriving::{arriving, Arriving};
pub use attachment::{
    attachment_chip, middle, path_icon, shown_name, size_label, ChipFace, ATTACHMENT_CHIP_W, ATTACHMENT_GAP, ATTACHMENT_STRIP_MAX_H,
};
pub use banner::{Banner, BannerTone};
pub use brand::brand_mark;
pub use change_table::{ChangeRow, ChangeTable, CHANGE_GROUP_SPACE, CHANGE_LIST_REACH, CHANGE_LIST_REACH_END};
pub use checklist::{CheckRow, CheckState};
pub use clipboard::{clipboard_text, copy_text};
pub use closable_tabs::{closable_tabs, ClosableTabs, TabEvent};
pub use code_asked::code_highlights;
pub use code_bars::{deleted_line, BarTone, CodeBar, MarkArea};
pub use code_colors::set_code_painter;
pub use code_language::{language_of, NO_GUESS};
pub use code_layer::{BlockAt, MarkHandlers};
pub use code_open::{note_writing, FenceOpen};
pub use code_parse::answer_colour_request;
pub use code_remote::{install_colour_process, stop_colouring, ColourAnswer, ColourJob, ColourProcess, ColourStop};
pub use code_rows::Place;
pub use code_view::CodeText;
pub use composer::{
    composer_button, composer_primary, quiet_chip, quiet_chip_hover, COMPOSER_BELOW_GAP, COMPOSER_BELOW_H, COMPOSER_BUTTON,
    COMPOSER_CHIP_H, COMPOSER_DOCK_PAD, COMPOSER_PAD, RADIUS_COMPOSER,
};
pub use context_menu::{is_menu_key, ContextMenu};
pub use controls::{
    button, check_mark, checkbox, disclosure_button, form_textarea, header_copy_button, icon_button, jump_to_latest, labeled_icon_button,
    over_rows, row_icon_button, search_input, select, swap_icon_button, switch, text_input, textarea, toggle_icon_button, ButtonKind,
    ControlSize, CONTROL_H, CONTROL_H_COMPACT,
};
pub use data_grid::DataGrid;
pub use data_grid_source::{
    CellTone, ColumnHead, GridCell, GridEvent, GridRect, GridSelection, GridSource, GridStatus, SelectionKind, SortOrder,
};
pub use dialog::{open_dialog, DialogSpec};
pub use dialog_rules::{hidden as is_hidden_char, reorders as reorders_text, shown_file_name};
pub use dialogs::{pick_new_path, pick_paths, Dialog, PickKind, PickOptions};
pub use field_note::{agent_marker, secret_note, warning_line};
pub use fonts::{load_fonts, FONT_FILES};
pub use form::{field_error, field_row, form_column, form_width, FormField};
pub use glide::{glide, Glide};
/// The Kit's slider state, which the owner of a `step_slider` keeps.
pub use gpui_base::slider::{SliderEvent, SliderState};
pub use grouped_rows::grouped_rows;
pub use grow::{given_up, grow, Grow};
pub use h_scroll::{h_scroll, HScroll};
pub use languages::{grammar_of_file, grammar_of_tag};
pub use lightbox::{open_lightbox, Lightbox};
pub use list_model::{ListEvent, ListKey, ListModel, ListRow, Rows, Splice};
pub use measure::{small_text_width, watch_width};
pub use measured_column::{column_body, mark_unread, measured_column, ColumnState, Item as ColumnItem, MeasuredColumn, MEASURE_BUDGET};
pub use menu_model::{MenuEntry, MenuItem};
pub use module_switch::{sliding_wash, Leaves, SlidingWash, Swap, SwapAt};
pub use morph::{ease_in_out, morph_bounds, ramp, Flight, Morph};
pub use motion::{activity_dots, after_layout, change_height, fade_in, flash, motion_off, settle_fill, ACTIVITY_W, HEIGHT_TIME};
pub use new_slot::{new_slot_button, pressable_apart};
pub use one_line::one_line;
pub use overlays::{bar_overlays, dismiss_overlays};
pub use panel::{
    filter_input, panel_row, panel_shadow, panel_tabs, ring_room, split_bar, text_action, PanelTab, PANEL_GAP, PANEL_INSET, PANEL_LABEL_H,
    PANEL_PAD, PANEL_ROW2_H, PANEL_ROW_H, PANEL_TAB_H,
};
pub use path_field::{PathField, PathFieldEvent};
pub use plain_text::{copy_exactly, frameless, plain_text, while_selecting, PlainText};
pub use reveal::{content_alpha, fade_in_place, fold, fold_room, shape_at, surface_alpha, Held, Retained, Tween};
pub use rows::{
    hover_caption, icon_slot, keep_activation, panel_pressable, pressable, running_dot, status_dot, tabular_figures, ACTION_REST_OPACITY,
    COLUMN, COMPOSER_GAP, COMPOSER_MAX_W, GAP_MESSAGE, GAP_QUIET, GAP_THOUGHT, GUTTER, LINE_BODY, LINE_CAPTION, LINE_QUIET, LINE_SM,
};
pub use scale::{px, scale, screen_px, set_scale};
pub use scroll::{bring_into_view, centered_scroll, scroll_y, scrollbar_for};
pub use section::{EmptyState, SectionCard, SettingRow};
pub use state_change::{chevron_slot, presence, state_dot, Chevron, Press};
pub use step_slider::{step_slider, Steps, STEP_SLIDER_H};
pub use swatch::{color_dot, swatch_color, SwatchPicker, SWATCHES};
pub use system_open::{open_approved, reveal, HostApproval, LocalPath, COPY_PATH, OPEN_WITH_DEFAULT, SHOW_IN_FILES};
pub use tab_bar::MenuBuilder;
pub use tab_model::{ClosableTab, TabHistory};
pub use tabs::{SegmentedTabs, TabItem, ToolbarTabs, TOOLBAR_TAB_MIN_H};
#[cfg(any(test, feature = "test-support"))]
pub use test_hooks::{column_width, drawn_colours, spend_draw_budget};
pub use text_lines::wrapped_lines;
pub use theme::{
    apply, CellColors, Level, Tokens, Tone, DIAGRAM_SERIES, DIAGRAM_TAG_TEXT, GAP_TIGHT, H_SCROLL_BAR_H, RADIUS_CARD, RADIUS_CONTROL,
    RADIUS_ISLAND, RADIUS_MD, RADIUS_PANEL, RADIUS_ROW, RADIUS_SM, ROW_BUTTON, ROW_H, ROW_PAD, SCROLL_MAX_LIST, SCROLL_MAX_TEXT, TEXT_BODY,
    TEXT_CAPTION, TEXT_COUNT, TEXT_DISPLAY, TEXT_SM, TREE_STEP,
};
pub use timing::{Follow, Opening, FRAME_BEHIND};
pub use travel::{Travel, TravelAt};
pub use unfold::{in_sight, unfold, Unfold};
pub use virtual_list::{RenderRow, RowState, VirtualList};
pub use way_back::{next_step, WayBack};
pub use widgets::{
    button_glyph, gauge, island, lucide, no_click, panel_card, pill, pill_of, pill_with_icon, ring, spinner, ICON_MD, ICON_SM,
};
pub use working_text::{working_text, SweepClock};
