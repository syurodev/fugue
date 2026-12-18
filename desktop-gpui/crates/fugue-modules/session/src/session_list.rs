//! The session list view: workspaces with their open sessions and the `Closed · N` fold. It only draws
//! what the store holds; a click is handed back to the caller through the two callbacks.
//! Mirrors the list part of `desktop/src/renderer/frame/Sidebar.tsx`.

use std::collections::HashSet;
use std::rc::Rc;

use fugue_kit::{lucide, pill, Tokens, Tone, ICON_SM, RADIUS_SM};
use fugue_store::{Env, GroupVm, SessionVm, Status, CLOSED_SHOWN};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, FontWeight, SharedString};
use gpui_component::tag::Tag;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

/// What a click on a row or a fold reports: the session id or the workspace id.
pub type OnPick = Rc<dyn Fn(&SharedString, &mut App)>;

/// What the list needs to draw one frame of itself.
pub struct SessionList<'a> {
    pub groups: &'a [GroupVm],
    pub selected: Option<&'a SharedString>,
    /// Workspaces whose `Closed` fold the user opened.
    pub fold_open: &'a HashSet<SharedString>,
    /// The filter text, trimmed and lowercased; empty lists everything.
    pub query: &'a str,
    pub on_select: OnPick,
    pub on_fold: OnPick,
}

fn env_badge(label: &SharedString, env: Env, cx: &App) -> Tag {
    let t = Tokens::of(cx);
    let tone = match env {
        Env::Dev => Tone { bg: t.fill_soft, fg: t.fg },
        Env::Stg => t.tone_warning,
        Env::Prod => t.tone_danger,
    };
    pill(label.clone(), tone.bg, tone.fg, cx)
}

impl SessionList<'_> {
    /// One section per workspace that has a session matching the filter.
    pub fn sections(&self, cx: &App) -> Vec<AnyElement> {
        let query = self.query;
        let matches = |s: &&SessionVm| query.is_empty() || s.title.to_lowercase().contains(query) || s.status_line.contains(query);
        self.groups
            .iter()
            .filter_map(|group| {
                let open: Vec<&SessionVm> = group.open.iter().filter(matches).collect();
                // A filter lists every match; the fold only exists while nothing is typed.
                let closed: Vec<&SessionVm> = group.closed.iter().filter(matches).collect();
                (!open.is_empty() || !closed.is_empty()).then(|| self.workspace(group, &open, &closed, !query.is_empty(), cx))
            })
            .collect()
    }

    fn workspace(&self, group: &GroupVm, open: &[&SessionVm], closed: &[&SessionVm], filtering: bool, cx: &App) -> AnyElement {
        let t = Tokens::of(cx);
        let (fg, muted, hover) = (t.fg, t.fg_muted, t.fill_soft);
        let selected_inside = closed.iter().any(|s| self.selected == Some(&s.id));
        let fold_open = filtering || selected_inside || self.fold_open.contains(&group.id);
        let shown = if filtering { closed.len() } else { CLOSED_SHOWN.min(closed.len()) };
        let group_id = group.id.clone();
        let on_fold = self.on_fold.clone();
        v_flex()
            .gap(px(2.0))
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(lucide(Lucide::ChevronDown, 12.0, cx))
                            .child(lucide(Lucide::FolderGit2, ICON_SM, cx))
                            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(group.name.clone())),
                    )
                    .children(group.badge.as_ref().map(|(label, env)| env_badge(label, *env, cx))),
            )
            .children(open.iter().map(|session| self.session(session, cx)))
            .when(!closed.is_empty() && !filtering, |el| {
                el.child(
                    h_flex()
                        .id(SharedString::from(format!("fold-{group_id}")))
                        .h(px(28.0))
                        .px_2()
                        .gap_1()
                        .items_center()
                        .rounded(px(RADIUS_SM + 4.0))
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .text_color(muted)
                        .hover(|style| style.bg(hover))
                        .on_click(move |_, _, cx| on_fold(&group_id, cx))
                        .child(lucide(if fold_open { Lucide::ChevronDown } else { Lucide::ChevronRight }, 12.0, cx))
                        .child(format!("Closed · {}", closed.len())),
                )
            })
            .when(fold_open, |el| el.children(closed.iter().take(shown).map(|session| self.session(session, cx))))
            .into_any_element()
    }

    fn session(&self, session: &SessionVm, cx: &App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let selected = self.selected == Some(&session.id);
        let dot = match session.status {
            Status::Ready => t.status_success,
            Status::Running => t.status_info,
            Status::NeedsApproval => t.status_warning,
            Status::Waiting => t.fg_subtle,
        };
        let (fg, muted, wash) = (t.fg, t.fg_muted, t.selected_wash);
        let (hover, warn) = (t.fill_soft, t.tone_warning);

        let id = session.id.clone();
        let on_select = self.on_select.clone();
        h_flex()
            .id(session.id.clone())
            .cursor_pointer()
            .on_click(move |_, _, cx| on_select(&id, cx))
            .min_h(px(32.0))
            .px(px(10.0))
            .py_1()
            .gap_2()
            .items_center()
            .justify_between()
            .rounded(px(RADIUS_SM + 4.0))
            .when(selected, |el| el.bg(wash))
            .when(!selected, |el| el.hover(|style| style.bg(hover)))
            .child(
                h_flex().gap_2().items_center().min_w_0().child(lucide(Lucide::Bot, ICON_SM, cx)).child(
                    v_flex().min_w_0().child(div().text_size(px(13.0)).text_color(fg).truncate().child(session.title.clone())).child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .text_size(px(11.0))
                            .text_color(muted)
                            .child(div().size(px(6.0)).flex_shrink_0().rounded_full().bg(dot))
                            .child(div().truncate().child(session.status_line.clone())),
                    ),
                ),
            )
            .when(session.pending_count > 0, |el| el.child(pill(session.pending_count.to_string(), warn.bg, warn.fg, cx)))
    }
}
