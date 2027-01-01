//! The session module's views: the transcript rows, the link and image policy, the composer and the
//! sidebar's session tree, and the Inbox slot that answers questions (FUG-418).
//!
//! Purpose: draw what `fugue-store` holds for sessions and hand the user's gestures back to the caller.
//! Owner: the session module (FUG-389).
//! Callers: `fugue-app`.

#[cfg(test)]
mod activity_view_tests;
mod agent_rows;
mod approval_card;
mod approval_preview;
mod approval_tail;
mod card_parts;
mod card_shell;
mod composer;
mod composer_add;
mod composer_agent;
mod composer_agent_view;
mod composer_arrival;
mod composer_command;
mod composer_command_view;
mod composer_context_panel;
mod composer_draft;
mod composer_effort;
mod composer_files;
mod composer_filter;
mod composer_input;
mod composer_library_rows;
mod composer_library_view;
mod composer_limits;
mod composer_mcp_panel;
mod composer_mcp_sign_in;
mod composer_menus;
mod composer_panels;
mod composer_paths;
mod composer_pills;
mod composer_row;
mod composer_status;
mod composer_status_data;
mod composer_tray;
mod composer_unfold;
mod diff_text;
mod inbox_inputs;
mod inbox_question;
mod inbox_secret;
mod inbox_slot;
mod keep_place;
#[cfg(test)]
mod keep_place_motion_tests;
#[cfg(test)]
mod keep_place_tests;
mod md_bridge;
#[cfg(test)]
mod new_slot_view_tests;
mod popout;
mod probed;
mod pull_card;
mod pull_face;
mod pull_intent;
mod pull_shown;
mod row;
mod row_diff;
mod row_markdown;
mod row_plain;
mod row_tool;
mod row_user;
mod sent_room;
mod session_tree_hold;
mod session_tree_view;
#[cfg(test)]
mod shimmer_view_tests;
mod stopped_banner;
mod subagent_card;
mod subagent_card_parts;
mod subagents_header;
mod subagents_now_bar;
mod subagents_slot;
#[cfg(test)]
mod subagents_slot_tests;
mod team_card;
mod team_card_parts;
mod to_end;
mod transcript_view;
mod tree_new_session;
mod tree_row;
mod trow;
mod trow_actions;
mod trow_attach;
mod trow_bubble;
mod trow_colours;
#[cfg(test)]
mod trow_colours_view_tests;
mod trow_delivery;
mod trow_detail;
mod trow_detail_blocks;
mod trow_detail_diff;
mod trow_detail_table;
mod trow_elapsed;
mod trow_file;
mod trow_line;
mod trow_live;
mod trow_message;
mod trow_notice;
mod trow_plan;
mod trow_pull;
mod trow_quiet;
mod trow_report;
mod trow_resumed;
#[cfg(test)]
mod trow_route_tests;
mod trow_subagent;
mod trow_tasks;
mod trow_thought;
mod trow_viewer;
mod trow_work;

pub use card_shell::install as install_cards;
pub use composer::{docked, Composer};
pub use composer_arrival::Arrival;
pub use composer_draft::centered;
pub use composer_files::drop_zone;
pub use composer_panels::install as install_composer;
pub use fugue_docview::{forget_linked, linked_locks, FileTarget, MenuAsk, OpenFile};
pub use inbox_slot::InboxSlotView;
pub use row::READING_COLUMN;
pub use session_tree_view::SessionTreeView;
pub use stopped_banner::{header_resume, stopped_banner};
pub use subagent_card::SubagentCard;
pub use subagents_slot::SubagentsSlotView;
pub use team_card::TeamCard;
pub use transcript_view::{TranscriptEvent, TranscriptView};
