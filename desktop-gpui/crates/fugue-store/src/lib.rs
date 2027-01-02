//! The GPUI models of the Fugue client: the sidebar's session tree, the transcript's live state, the accounts, the vault, the database connections, the settings (preferences and workspace configuration),
//! the host-to-UI bridge and the mapping of host errors to failures.
//!
//! Purpose: hold what the views show and turn hostlink updates into model changes. It is the only layer
//! that sees the hostlink; the views get the types they need re-exported from here.
//! Owner: the store layer (FUG-389, FUG-400).
//! Callers: `fugue-module-session`, `fugue-module-accounts`, `fugue-module-vault`, `fugue-module-database`, `fugue-app`.

mod accounts;
mod accounts_errors;
mod accounts_model;
mod age;
mod agent_fill;
mod agent_requests;
mod agent_screen;
#[cfg(any(test, feature = "test-support"))]
mod agent_screen_contract;
mod agent_script;
mod agent_store;
mod agent_value;
mod agent_words;
mod approvals;
mod approvals_draft;
mod approvals_model;
#[cfg(test)]
mod approvals_question_tests;
mod approvals_sent;
#[cfg(test)]
mod approvals_tests;
mod approvals_words;
mod arrivals;
#[cfg(test)]
mod arrivals_tests;
mod attach_model;
mod attach_read;
mod clock;
mod code_marks;
mod code_reads;
mod code_tabs;
mod command_menu;
mod command_rows;
mod command_text;
mod composer;
mod composer_button;
mod composer_compact;
mod composer_drafts;
mod composer_effect;
mod composer_files;
#[cfg(test)]
mod composer_files_tests;
mod composer_handoff;
mod composer_history;
#[cfg(test)]
mod composer_hold_tests;
mod composer_label;
mod composer_library;
mod composer_menu_read;
mod composer_model;
#[cfg(test)]
mod composer_named_tests;
#[cfg(test)]
mod composer_own_turn_tests;
mod composer_paste;
mod composer_picks;
mod composer_resend;
#[cfg(test)]
mod composer_resend_tests;
#[cfg(test)]
mod composer_retry_tests;
mod composer_stop;
#[cfg(test)]
mod composer_stop_delivery_tests;
#[cfg(test)]
mod composer_stop_tests;
mod composer_stopped;
#[cfg(test)]
mod composer_stopped_tests;
#[cfg(test)]
mod composer_switch_tests;
#[cfg(test)]
mod composer_tests;
mod composer_typed;
mod composer_words;
mod composer_write;
mod controls_model;
#[cfg(test)]
mod controls_model_tests;
mod controls_store;
mod database;
mod database_actions;
mod database_errors;
#[cfg(feature = "test-support")]
mod database_fake;
mod database_form;
mod database_lists;
mod database_model;
mod database_read;
mod database_table;
mod database_table_ops;
#[cfg(test)]
mod database_table_r2_tests;
#[cfg(test)]
mod database_table_tests;
mod database_table_types;
#[cfg(test)]
mod database_test_support;
mod database_tree;
mod demo_attachments;
mod demo_composer;
mod demo_controls;
mod demo_diagrams;
mod demo_files;
mod demo_menu;
mod demo_motion;
mod demo_names;
mod demo_pulls;
mod demo_reports;
mod demo_rows;
mod demo_states;
mod demo_stopped;
mod demo_subagents;
mod demo_tool_rows;
mod demo_turn;
mod demo_turn_script;
mod detail_model;
mod diagram_model;
mod diagrams;
mod draft_book;
mod dropped_paths;
mod elapsed_ticker;
mod env;
mod failure;
mod failure_codes;
mod generator;
mod grid_model;
mod grid_types;
mod hold;
pub use database::{DatabaseEvent, DatabaseStore};
pub use database_actions::{DbTestRun, DbWrite};
pub use database_errors::{database_step_failure, database_warning_text, DbFailure, DbOp};
pub use database_model::{DatabaseState, DbWithheld};
pub use database_read::{DbNodeKey, DbRead, DbStatus};
pub use database_table::{DbCountState, DbSort, DbTableKey, DbTableSession, DbTableStatus, PendingBrowse, TABLE_PAGE_ROWS, TABLE_ROW_CAP};
pub use fugue_hostlink::{
    DbAuth, DbBrowseRequest, DbBrowseResponse, DbColumn, DbConnection, DbCountResult, DbEngine, DbFkJump, DbForeignKey, DbIdent, DbIndex,
    DbKey, DbNodeContent, DbObject, DbObjectKind, DbParsedUrl, DbResult, DbResultColumn, DbRow, DbSave, DbSaveMode, DbSchema, DbScope,
    DbSecrets, DbSshChoice, DbSslMode, DbStatementError, DbStep, DbStepStatus, DbTableDescription, DbTestResult, DbTestStep, DbValue,
    DbValueKind, DbWarning, DbWarningCode,
};
pub use hold::{near, AppMove};
pub use row_motion::Top;
mod image_cache;
mod items;
mod landing;
mod layout;
mod layout_doc;
mod layout_payload;
mod layout_sync;
mod live;
#[cfg(any(test, feature = "test-support"))]
mod live_report;
mod live_turn;
mod login_urls;
mod message_actions;
mod preferences;
mod preferences_model;
mod presses;
mod prompt_templates;
mod pulls_model;
mod quota;
mod requester;
mod room;
mod row_motion;
mod rows_apply;
mod rows_model;
mod send_now;
mod session_follow;
mod session_panes;
#[cfg(test)]
mod session_panes_tests;
mod session_tree_listing;
mod session_tree_model;
mod session_tree_quick;
mod session_tree_reach;
mod session_tree_rows;
mod session_tree_search;
mod session_tree_shown;
mod session_tree_team;
mod session_tree_view_state;
mod settings_errors;
mod shimmer;
#[cfg(test)]
mod shimmer_store_tests;
#[cfg(feature = "shots")]
mod shots;
#[cfg(feature = "shots")]
mod shots_database_table;
#[cfg(feature = "shots")]
mod shots_detail;
#[cfg(feature = "shots")]
mod shots_images;
#[cfg(feature = "shots")]
mod shots_plan;
#[cfg(feature = "shots")]
mod shots_subagents;
#[cfg(feature = "shots")]
mod shots_tasks;
mod shown_union;
mod sidebar_view_store;
mod slot_payload;
mod store;
mod store_apply;
mod store_pulls;
mod stream;
mod subagents_model;
mod subagents_store;
mod task_controls;
#[cfg(feature = "test-support")]
mod test_support;
#[cfg(feature = "test-support")]
pub use test_support::SecretReads;
mod transcript;
mod transcript_actions;
mod transcript_prompts;
mod turn_watch;
mod vault;
mod vault_errors;
mod vault_model;
mod window_pool;
mod window_state;
mod workspace_config;
mod workspace_config_model;
mod zoomed;

pub use accounts::{AccountsEvent, AccountsStore};
pub use accounts_model::{
    is_running_login_state, AccountState, AccountsState, LoginEntry, CHECK_OUTCOME_TIMED_OUT, CLI_NOT_INSTALLED,
    EXTRA_ACCOUNTS_UNSUPPORTED, LOGIN_LOGGED_IN, LOGIN_LOGGED_OUT, LOGIN_STATE_CANCELLED, LOGIN_STATE_FAILED, LOGIN_STATE_NEEDS_TERMINAL,
    LOGIN_STATE_STARTED, LOGIN_STATE_SUCCEEDED, LOGIN_STATE_TIMED_OUT, LOGIN_STATE_UNSUPPORTED, LOGIN_STATE_WAITING,
    QUOTA_STATUS_ALLOWED_WARNING, QUOTA_STATUS_REJECTED,
};
pub use age::{format_age, format_paused_chip, format_window_reset};
pub use agent_fill::{AgentFill, Changes, FieldChange};
pub use agent_requests::AskReason;
pub use agent_screen::{AgentScreen, SecretState};
#[cfg(feature = "test-support")]
pub use agent_screen_contract::{agent_screen_contract, Deciding, ScreenCase};
pub use agent_store::{AgentEvent, AgentStore};
pub use agent_value::FieldValue;
pub use agent_words::{
    banner_words, newer_words, question_words, refused_words, secret_words, yes_label, ALSO_SENT_NOTE, ENDPOINT_MARK, KEEP_MINE,
    MAY_MOVE_MARK, OTHER_MARK, SECRETS_DROPPED, SECRET_DROPPED, TRUST_ANCHOR_MARK,
};
pub use approvals::ApprovalsStore;
pub use approvals_draft::{too_long, Draft as AnswerDraft, QuestionDraft, SecretMode};
pub use approvals_model::{ApprovalsState, Entry as ApprovalEntry, Phase as ApprovalPhase, MOVE_GUARD};
pub use approvals_words::answer_failure_text;
pub use arrivals::{Arrivals, TreeArrivals};
pub use attach_model::{Attached, FileState, Tray};
pub use attach_read::Picked;
pub use clock::{parse_rfc3339_ms, Clock};
pub use code_marks::{ChangedLines, FileMarks};
pub use code_reads::{CodeReads, Renamed};
pub use code_tabs::{CodeState, CodeTab, MAX_CODE_TABS};
pub use command_menu::{
    Decision as MenuDecision, Item as MenuItem, MenuContext, MenuKey, MenuState, MenuView, Pick as MenuPick, Section as MenuSection,
};
pub use command_text::{Edit as MenuEdit, MenuKind};
pub use composer::{ComposerEvent, ComposerStore};
pub use composer_button::{composer_buttons, ComposerButtons, PrimaryButton};
pub use composer_files::Added;
pub use composer_history::{matches_words, recent_prompts, History, HistoryKey};
pub use composer_library::{ComposerLibrary, LibraryFile, LibraryStorage};
pub use composer_model::{Action as ComposerAction, ComposerState, Handoff as ComposerHandoff, Op as ComposerOp, Target as ComposerTarget};
pub use composer_paste::{Paste, LONG_PASTE_MIN_CHARS, LONG_PASTE_MIN_LINES};
pub use composer_words::failure_text;
pub use controls_model::{quota_heavy, Controls, McpWrite, Reading, SignIn, SignInLink};
pub use demo_turn_script::DemoReader;
pub use detail_model::{tool_default_open, tool_toggle_key, DetailCache, DetailState, MAX_DETAIL_BYTES, MAX_DETAIL_ENTRIES};
pub use diagram_model::{DiagramKey, Drawing};
pub use diagrams::{
    diagrams, install_diagrams, DiagramLook, DiagramPicture, DiagramRoom, Diagrams, DrawDiagram, DrawError, DrawnDiagram, INLINE_LEAST,
};
pub use elapsed_ticker::ElapsedTicker;
pub use env::{
    env_flag, env_switch, full_load, perf_enabled, LOAD_DIFF_LINES, LOAD_DIFF_SESSION, LOAD_QUIET_HISTORY, LOAD_STREAMING_SESSION,
};
pub use failure::{classify_host_error, classify_link_error, Failure, FailureAction, FailureCode, Tone};
#[cfg(feature = "test-support")]
pub use fugue_hostlink::{DatabaseCommand, DatabaseUpdate};
// What an agent asks to be shown, typed and checked by the link (FUG-514).
pub use fugue_hostlink::{AgentAction, AgentEffect, AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentValue};
pub use fugue_hostlink::{ChangeKind, CodeCommand, CodeUpdate, FileAt, FileBody, FileRead, LinkVerdict, MarksAsk, RpcFailure};
pub use fugue_hostlink::{ContextCategory, ContextUsage, McpServer, McpState, MAX_CALLBACK_URL_BYTES};
pub use grid_model::GridModel;
pub use grid_types::{
    Cell as GridCell, Column as GridColumn, Direction, DropZone, Opened, Placed, Preset, SessionOpening, Slot, SlotId, SlotKind, Split,
    MAX_COLUMNS, MAX_ROWS, MIN_SHARE,
};
pub use image_cache::{
    image_shape, is_picture, raster_format, ImageCache, ImageKey, ImageShape, ImageState, ViewState, MAX_IMAGE_CACHE_BYTES,
    MAX_IMAGE_ENTRIES,
};
pub use items::{Diff, DiffLine, DiffOp, Item, Kind, Tool, ToolIcon};
pub use layout::{LayoutEvent, LayoutStore, MAIN_WINDOW_ID, WINDOW_IDS};
pub use layout_doc::{is_session_id, Restored as RestoredLayout, MAX_SESSION_ID_BYTES, SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
pub use live::NEAR_TOP_ROWS;
pub use live_turn::LiveTurn;
pub use login_urls::{extract_login_urls, safe_https_target, LoginUrl, BLOCKED_HTTPS_URL_ERROR};
pub use message_actions::{
    copy_source, elapsed_label, elapsed_ms, format_duration, has_actions, keeps_ticking, Copied, COPIED_MS, MAX_TICK_MS, TICK_MS,
};
pub use preferences::{PreferencesEvent, PreferencesStore};
pub use preferences_model::PreferencesState;
pub use presses::Press;
pub use prompt_templates::{default_template_title, PromptTemplate};
pub use pulls_model::{OpenPulls, PullsState};
pub use quota::{
    format_window_right_text, format_window_tooltip, fullest, group_windows, headline_windows, next_reset_ms, quota_row_label,
    window_is_over, window_tone, BarTone,
};
pub use room::{Margins, Port, Room, RoomRow};
pub use row_motion::{last_user_row, Anchor, Fade, RowEnter, Target as AnchorTarget, ENTER_MS};
pub use rows_model::{fold_key, nested_key, Change, ItemRec, Phase as TranscriptPhase, Read as RowsRead, RowsState, Splice, TextRec};
pub use send_now::{SendNowWords, WAITING};
pub use session_panes::SessionPane;
pub use session_tree_model::{Read, Signal, TreeState, WorkspaceTree, SETTLE};
pub use session_tree_quick::{QuickEntry, QuickTarget};
pub use session_tree_rows::{Nav, Row, RowKind, LOADING_NOTE};
pub use shimmer::{Lit, Shimmer};
#[cfg(feature = "shots")]
pub use shots::{settings_scene, SettingsScene};
#[cfg(feature = "shots")]
pub use shots_database_table::{database_table_answer, database_table_scene, database_table_store};
#[cfg(feature = "shots")]
pub use shots_detail::{detail_transcript, DetailScene};
#[cfg(feature = "shots")]
pub use shots_images::{images_transcript, ImagesScene};
#[cfg(feature = "shots")]
pub use shots_plan::{plan_transcript, PlanScene};
#[cfg(feature = "shots")]
pub use shots_subagents::{subagents_fold_transcript, subagents_store_scene, SubagentsScene};
#[cfg(feature = "shots")]
pub use shots_tasks::{tasks_transcript, TasksScene};
pub use shown_union::WindowKey;
pub use slot_payload::SlotPayload;
pub use store::{NewSessionAsked, SessionRowOpened, SessionStartedByDraft, SessionStore, SessionsGone};
pub use subagents_model::{SubagentsPhase, SubagentsRead, SubagentsState};
pub use subagents_store::SubagentsStore;
pub use task_controls::TaskControls;
pub use transcript::Transcript;
pub use turn_watch::TurnsEnded;
pub use vault::{VaultEvent, VaultStore};
pub use vault_model::{Failed, Gate, Op as VaultOp, Phase as VaultPhase, VaultState};
pub use window_pool::{is_main as is_main_window, lowest_free as lowest_free_window_id, pool_index as window_pool_index, MAX_WINDOWS};
pub use window_state::WindowState;
pub use workspace_config::{WorkspaceConfigEvent, WorkspaceConfigStore};
pub use workspace_config_model::{
    resolve_workspace_id, Failed as WorkspaceConfigFailed, Op as WorkspaceConfigOp, Read as WorkspaceConfigRead, SavePlan,
    WorkspaceConfigState,
};

pub use fugue_hostlink::{FileKind, MAX_CHECK_FILES};
pub use fugue_hostlink::{Found, FoundPath, MenuAnswer, MenuRead, MAX_MENU_QUERY_BYTES};
// The one hostlink type the views need; the store re-exports it so modules never depend on the hostlink.
pub use fugue_hostlink::{
    pb::transcript::{
        transcript_row_spec::Detail as RowDetail, TranscriptCodeChangeRow, TranscriptCompactedRow, TranscriptFileRefAnnotation,
        TranscriptFileSummary, TranscriptGroupEntry, TranscriptHookRow, TranscriptImageAnnotation, TranscriptLinkAnnotation,
        TranscriptMessageAttachment, TranscriptMessageText, TranscriptNoticeRow, TranscriptPlanRow, TranscriptPlanStep,
        TranscriptReasoningRow, TranscriptRowChip, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec, TranscriptSubagentReportRow,
        TranscriptTextAnnotations, TranscriptTurnDiffRow, TranscriptVendorExitRow, TranscriptWorkGroup,
    },
    Account, DetailBody, DetailCut, DetailEntry, DetailLabels, DetailText, DiffBody, DiffFile, DiffHunk, DiffLine as DetailDiffLine,
    DiffLineKind, EntriesBody, FetchedBody, FollowRefused, HostError, ImagePayload, ItemDetail, JiraBody, LinkError, LinkState, LoginCode,
    LoginProgress, McpErrorBody, NewSecret, NodeKind, PullRequest, PullState, QuotaWindow, RowState, Secret, SecretScope, SecretText,
    SessionPulls, SessionTree, SubagentAvatar, SubagentList, SubagentNowBar, SubagentRowsPage, SubagentRun, SubagentWording, TableBody,
    TableCell, TableCellKind, TerminalBody, TerminalSpan, TreeNode, TreeRow, VendorKind, Workspace,
};
// The settings screen's values: the desktop preferences and a workspace's configuration (FUG-427).
pub use fugue_hostlink::MAX_FOLLOWED;
// What the app's host starter needs to bound its restarts and to leave a stopped host alone (FUG-662).
pub use fugue_hostlink::{host_file_left, Recovery};
pub use fugue_hostlink::{
    normalize_ui_scale, zoom_in, zoom_out, ConfigError, ConfigIssue, EffectiveConfig, EffectiveRow, PendingPolicy, PolicyChange,
    Preferences, PreferencesGuard, RawToml, Recency, SessionOrder, SidebarView, ThemeMode, Tier, WorkspaceDetail, WorkspaceSummary,
    DEFAULT_UI_SCALE, MAX_CONFIG_BYTES, MAX_SAVE_BYTES, UI_SCALES,
};
// The approvals' values: the host's card, drawn as it is (FUG-416).
pub use fugue_hostlink::{
    ltr, ApprovalRequest, Card as ApprovalCard, CardAction, CardKind, Emphasis, Preview as CardPreview, QuestionForm, QuestionOption,
    Requirement, RiskTone, SecretForm,
};
// The composer's values: what the host offers for the draft and the session (FUG-413).
pub use fugue_hostlink::{
    Choice as DraftChoice, Draft as DraftView, EffortChip, Level as EffortLevel, Mode as ComposerMode, ModelGroup, ModelRow,
    SessionComposer, SessionInfo, StoppedNotice,
};
