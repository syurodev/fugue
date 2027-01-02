//! Single table data tab view (FUG-531): compact toolbar with WHERE filter, row count and Reload,
//! inline status banners, and `ui_kit::DataGrid`.

use fugue_store::{DatabaseStore, DbFkJump, DbObjectKind, DbTableKey, DbTableStatus};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, EventEmitter, Render, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, icon_button, lucide, px, shown_file_name, spinner, tabular_figures, text_input, Banner, BannerTone, ButtonKind, ControlSize,
    DataGrid, GridEvent, GridSource as _, Tokens, TEXT_BODY, TEXT_CAPTION,
};

use crate::table::format::{build_fk_jump, describe_column_index};
use crate::table::snapshot::ViewSnapshot;
use crate::table::{TableGridSource, TableTarget};

pub enum WorkbenchEvent {
    FkJump { target: Box<TableTarget>, fk_jump: DbFkJump },
    AskPassword { connection_id: String },
}

pub struct TableWorkbench {
    store: Entity<DatabaseStore>,
    workspace_id: String,
    target: TableTarget,
    key: DbTableKey,
    source: Entity<TableGridSource>,
    grid: Entity<DataGrid<TableGridSource>>,
    filter: Entity<InputState>,
    synced_applied: String,
    prompted_password: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkbenchEvent> for TableWorkbench {}

impl TableWorkbench {
    pub fn new(
        owner: u64,
        store: Entity<DatabaseStore>,
        workspace_id: String,
        target: TableTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = target.key(owner, &workspace_id);
        let source = cx.new(|_| TableGridSource::default());
        let label = format!("{} rows", target.qualified_display());
        let (store_for_retry, key_for_retry) = (store.clone(), key.clone());
        let grid = cx.new(|cx| {
            DataGrid::new(source.clone(), label, cx).empty_text("No rows").retry_slot(move |_, _| {
                let (store, key) = (store_for_retry.clone(), key_for_retry.clone());
                button("grid-retry", "Reload", ButtonKind::Secondary, ControlSize::Compact)
                    .on_click(move |_, _, cx| {
                        store.update(cx, |s, cx| s.reload_table(&key, cx));
                    })
                    .into_any_element()
            })
        });
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("WHERE filter (press Enter)"));
        let subscriptions = vec![
            cx.observe(&store, |this, _, cx| this.sync(cx)),
            cx.subscribe_in(&grid, window, Self::grid_event),
            cx.subscribe_in(&filter, window, |this, filter, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let text = filter.read(cx).value().to_string();
                    let key = this.key.clone();
                    this.store.update(cx, |s, cx| s.browse_table(&key, text, cx));
                }
            }),
        ];
        let mut this = Self {
            store,
            workspace_id,
            target,
            key,
            source,
            grid,
            filter,
            synced_applied: String::new(),
            prompted_password: false,
            _subscriptions: subscriptions,
        };
        this.sync(cx);
        this
    }

    pub fn target(&self) -> &TableTarget {
        &self.target
    }

    pub fn key(&self) -> &DbTableKey {
        &self.key
    }

    pub fn is_composing(&self, cx: &App) -> bool {
        self.filter.read(cx).is_composing()
    }

    pub fn clear_local(&mut self, cx: &mut Context<Self>) {
        self.synced_applied.clear();
        self.prompted_password = false;
        self.source.update(cx, |src, cx| {
            src.clear();
            cx.notify();
        });
    }

    pub fn row_count(&self, cx: &App) -> usize {
        self.source.read(cx).rows()
    }

    pub fn filter_text(&self, cx: &App) -> String {
        self.filter.read(cx).value().to_string()
    }

    pub fn sync_filter_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let applied = self.store.read(cx).state().table_session(&self.key).map(|s| s.applied_filter.clone());
        if let Some(applied) = applied.filter(|v| *v != self.synced_applied) {
            let current = self.filter.read(cx).value().to_string();
            // Only overwrite when the input has not been edited since the last applied filter.
            if current == self.synced_applied {
                self.synced_applied = applied.clone();
                self.filter.update(cx, |input, cx| input.set_value(applied, window, cx));
            } else {
                self.synced_applied = applied;
            }
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let known_gen = self.source.read(cx).generation();
        let (needs_pw, delta) = match self.store.read(cx).state().table_session(&self.key) {
            Some(session) => (session.needs_password, Some(TableGridSource::snapshot(session, known_gen))),
            None => (false, None),
        };
        if needs_pw && !self.prompted_password {
            self.prompted_password = true;
            cx.emit(WorkbenchEvent::AskPassword { connection_id: self.target.connection_id.clone() });
        } else if !needs_pw {
            self.prompted_password = false;
        }
        let src = self.source.clone();
        match delta {
            Some(delta) => src.update(cx, |grid_src, cx| {
                grid_src.apply_sync(delta);
                cx.notify();
            }),
            None => src.update(cx, |grid_src, cx| {
                grid_src.clear();
                cx.notify();
            }),
        }
        cx.notify();
    }

    fn grid_event(&mut self, _: &Entity<DataGrid<TableGridSource>>, event: &GridEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event {
            GridEvent::NearEnd => {
                let key = self.key.clone();
                self.store.update(cx, |s, cx| s.fetch_next_page(&key, cx));
            }
            GridEvent::Sort { col } => {
                let src = self.source.read(cx);
                let Some(result_col) = src.result_column(*col) else { return };
                let Some(col_idx) = describe_column_index(src.description(), result_col) else { return };
                let key = self.key.clone();
                self.store.update(cx, |s, cx| s.sort_table(&key, col_idx, cx));
            }
            GridEvent::Jump { row, col } => {
                let src = self.source.read(cx);
                let (Some(desc), Some(db_row)) = (src.description(), src.row(*row)) else { return };
                let Some((fk, fk_jump)) = build_fk_jump(desc, db_row, *col, src.columns_slice()) else { return };
                let target = TableTarget {
                    connection_id: self.target.connection_id.clone(),
                    database: self.target.database.clone(),
                    schema: fk.ref_schema,
                    object: fk.ref_table,
                    kind: DbObjectKind::Table,
                };
                cx.emit(WorkbenchEvent::FkJump { target: Box::new(target), fk_jump });
            }
            _ => {}
        }
    }

    fn object_icon(&self) -> Lucide {
        match self.target.kind {
            DbObjectKind::View => Lucide::Eye,
            DbObjectKind::MaterializedView => Lucide::Layers,
            _ => Lucide::Table,
        }
    }

    fn toolbar(&self, info: &ViewSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let (store, key) = (self.store.clone(), self.key.clone());
        let reload_store = store.clone();
        let reload_key = key.clone();
        let counting = info.counting;
        let disabled = info.disabled;
        let count_text = info.count_text.clone();

        let count_action = if counting {
            button("cancel-count", "Cancel", ButtonKind::Secondary, ControlSize::Compact)
                .icon(spinner(12.0, t.fg_muted))
                .on_click(move |_, _, cx| {
                    store.update(cx, |s, cx| s.cancel_count(&key, cx));
                })
                .into_any_element()
        } else {
            button("count-rows", "Count rows", ButtonKind::Ghost, ControlSize::Compact)
                .disabled(disabled)
                .on_click(move |_, _, cx| {
                    store.update(cx, |s, cx| s.count_rows(&key, cx));
                })
                .into_any_element()
        };

        let reload = if info.running_query {
            button("table-stop", "Stop", ButtonKind::Secondary, ControlSize::Compact)
                .icon(spinner(12.0, t.fg_muted))
                .disabled(info.canceling)
                .on_click(move |_, _, cx| {
                    reload_store.update(cx, |s, cx| s.cancel_query(&reload_key, cx));
                })
                .into_any_element()
        } else {
            icon_button("table-reload", ButtonKind::Ghost, Lucide::RefreshCw, "Reload table", ControlSize::Compact, cx, move |_, _, cx| {
                reload_store.update(cx, |s, cx| s.reload_table(&reload_key, cx));
            })
            .into_any_element()
        };

        let title_group = h_flex()
            .gap_2()
            .items_center()
            .flex_shrink_0()
            .child(lucide(self.object_icon(), 14.0, cx).text_color(t.fg_muted))
            .child(
                div()
                    .text_size(px(TEXT_BODY))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(t.fg)
                    .child(self.target.qualified_display()),
            )
            .children(
                count_text
                    .map(|text| div().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).font_features(tabular_figures()).child(text)),
            );

        let filter_box = div().flex_1().min_w(px(160.0)).max_w(px(460.0)).child(text_input(&self.filter, ControlSize::Compact));

        let right_group = h_flex().gap_2().items_center().flex_shrink_0().child(count_action).child(reload);

        h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_3()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(t.border_subtle)
            .bg(t.surface_base)
            .child(title_group)
            .child(filter_box)
            .child(right_group)
            .into_any_element()
    }

    fn banners(&self, info: &ViewSnapshot, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !info.has_session {
            return Vec::new();
        }
        let mut out = Vec::new();
        let (store, key) = (self.store.clone(), self.key.clone());

        if let DbTableStatus::Failed(f) = &info.status {
            if f.code == "database.warning_required" && info.has_pending_warning {
                let (ack_s, ack_k) = (store.clone(), key.clone());
                let (dis_s, dis_k) = (store.clone(), key.clone());
                out.push(
                    Banner::new(BannerTone::Warning, "This connection is protected. Confirm before running this filter.")
                        .title("Confirmation required")
                        .action("warn-run", "Run anyway", move |_, _, cx| {
                            ack_s.update(cx, |s, cx| s.acknowledge_warning(&ack_k, cx));
                        })
                        .on_dismiss("warn-cancel", "Cancel", move |_, _, cx| {
                            dis_s.update(cx, |s, cx| s.dismiss_warning(&dis_k, cx));
                        })
                        .into_any_element(),
                );
            } else if info.needs_password {
                let conn_id = self.target.connection_id.clone();
                let weak = cx.weak_entity();
                out.push(
                    Banner::new(BannerTone::Warning, f.message)
                        .action("table-pw", "Enter password", move |_, _, cx| {
                            weak.update(cx, |_, cx| cx.emit(WorkbenchEvent::AskPassword { connection_id: conn_id.clone() })).ok();
                        })
                        .into_any_element(),
                );
            } else if info.session_closed {
                let (rel_s, rel_k) = (store.clone(), key.clone());
                out.push(
                    Banner::new(BannerTone::Warning, "Session closed. Reload to open a new session.")
                        .action("session-reload", "Reload", move |_, _, cx| {
                            rel_s.update(cx, |s, cx| s.reload_table(&rel_k, cx));
                        })
                        .into_any_element(),
                );
            } else if info.cursor_expired {
                let (rel_s, rel_k) = (store.clone(), key.clone());
                out.push(
                    Banner::new(BannerTone::Info, "Results expired after 5 minutes of inactivity.")
                        .action("cursor-reload", "Reload", move |_, _, cx| {
                            rel_s.update(cx, |s, cx| s.reload_table(&rel_k, cx));
                        })
                        .into_any_element(),
                );
            } else if info.has_rows {
                out.push(Banner::new(BannerTone::Danger, f.message).into_any_element());
            }
        } else if let DbTableStatus::StatementError(err) = &info.status {
            let msg = if err.message.is_empty() { err.error_code.clone() } else { shown_file_name(&err.message) };
            out.push(Banner::new(BannerTone::Danger, msg).title("Query error").into_any_element());
        } else if info.cursor_expired {
            let (rel_s, rel_k) = (store.clone(), key.clone());
            out.push(
                Banner::new(BannerTone::Info, "Results expired after 5 minutes of inactivity.")
                    .action("cursor-reload", "Reload", move |_, _, cx| {
                        rel_s.update(cx, |s, cx| s.reload_table(&rel_k, cx));
                    })
                    .into_any_element(),
            );
        }

        if let Some(f) = &info.describe_error {
            let (rel_s, rel_k) = (store.clone(), key.clone());
            out.push(
                Banner::new(BannerTone::Warning, format!("{} Sorting and foreign keys are unavailable.", f.message))
                    .title("Table details unavailable")
                    .action("describe-reload", "Reload", move |_, _, cx| {
                        rel_s.update(cx, |s, cx| s.reload_table(&rel_k, cx));
                    })
                    .into_any_element(),
            );
        }

        if info.at_row_cap {
            out.push(Banner::new(BannerTone::Info, "Stopped at 50,000 rows.").quiet().into_any_element());
        }

        if let Some(f) = &info.count_failed {
            out.push(Banner::new(BannerTone::Warning, f.message).into_any_element());
        } else if let Some(err) = &info.count_error {
            let msg = if err.message.is_empty() { err.error_code.clone() } else { shown_file_name(&err.message) };
            out.push(Banner::new(BannerTone::Warning, msg).title("Count error").into_any_element());
        }

        let _ = &self.workspace_id;
        out
    }
}

impl Render for TableWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_filter_value(window, cx);
        let behind = {
            let src = self.source.read(cx);
            match self.store.read(cx).state().table_session(&self.key) {
                Some(s) => src.generation() != s.generation || src.rows() != s.rows.len(),
                None => src.rows() > 0 || src.description().is_some(),
            }
        };
        if behind {
            self.sync(cx);
        }
        let info = ViewSnapshot::from_session(self.store.read(cx).state().table_session(&self.key));
        let toolbar = self.toolbar(&info, cx);
        let banners = self.banners(&info, cx);
        let canvas_bg = Tokens::of(cx).canvas_bg;
        let banner_strip = (!banners.is_empty()).then(|| v_flex().w_full().px_3().pt_2().gap_2().children(banners));
        let grid_wrap = div().flex_1().min_h_0().w_full().p_2().child(self.grid.clone());
        v_flex().size_full().min_h_0().bg(canvas_bg).child(toolbar).children(banner_strip).child(grid_wrap)
    }
}
