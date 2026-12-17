//! Sidebar island: header, new-session button, filter field and the grouped session list.
//! Mirrors `desktop/src/renderer/frame/Sidebar.tsx` and the Kit's `SidebarShell`.

use gpui::prelude::*;
use gpui::{div, px, App, Context, FontWeight, Hsla, IntoElement, SharedString};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::Input;
use gpui_component::tag::Tag;
use gpui_component::{h_flex, v_flex, Sizable as _};
use gpui_kit_assets::IconName as Lucide;

use crate::island;
use crate::sample_data::{Env, Status};
use crate::session_list::{GroupVm, SessionVm, CLOSED_SHOWN};
use crate::theme::{Tokens, RADIUS_MD, RADIUS_SM};
use crate::widgets::{icon_button, lucide, no_click, ICON_SM};
use crate::AppFrame;

pub const SIDEBAR_WIDTH: f32 = 260.0;

fn pill(label: impl Into<SharedString>, bg: Hsla, fg: Hsla) -> Tag {
    Tag::custom(bg, fg, Hsla::transparent_black()).rounded_full().xsmall().px(px(6.0)).text_size(px(11.0)).child(label.into())
}

fn env_badge(label: &SharedString, env: Env, cx: &App) -> Tag {
    let t = Tokens::of(cx);
    let tone = match env {
        Env::Dev => crate::theme::Tone { bg: t.fill_soft, fg: t.fg },
        Env::Stg => t.tone_warning,
        Env::Prod => t.tone_danger,
    };
    pill(label.clone(), tone.bg, tone.fg)
}

impl AppFrame {
    pub fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (fg, border, fill_soft) = (t.fg, t.border_subtle, t.fill_soft);
        let query = self.filter.read(cx).value().trim().to_lowercase();

        let header = h_flex()
            .h(px(40.0))
            .flex_shrink_0()
            .px_3()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(border)
            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child("Workspaces"))
            .child(icon_button("new-workspace", Lucide::Plus, "New workspace", ICON_SM, 24.0, cx, no_click));

        let toolbar =
            v_flex()
                .flex_shrink_0()
                .gap_2()
                .px_3()
                .pt_3()
                .pb_2()
                .child(
                    // The Kit centres a button's content and keeps the knob private, so the content is
                    // passed as a full-width child to get the Electron start alignment.
                    Button::new("new-session")
                        .secondary()
                        .w_full()
                        .h(px(28.0))
                        .rounded(px(RADIUS_SM + 4.0))
                        .child(
                            h_flex().w_full().gap_2().px_1().items_center().child(lucide(Lucide::Plus, ICON_SM, cx)).child("New session"),
                        )
                        .on_click(no_click),
                )
                .child(div().h(px(32.0)).rounded(px(RADIUS_MD)).bg(fill_soft).child(
                    Input::new(&self.filter).h_full().appearance(false).bordered(false).prefix(lucide(Lucide::Search, ICON_SM, cx)),
                ));

        let matches = |s: &&SessionVm| query.is_empty() || s.title.to_lowercase().contains(&query) || s.status_line.contains(&query);
        let sections: Vec<_> = self
            .groups
            .iter()
            .filter_map(|group| {
                let open: Vec<&SessionVm> = group.open.iter().filter(matches).collect();
                // A filter lists every match; the fold only exists while nothing is typed.
                let closed: Vec<&SessionVm> = group.closed.iter().filter(matches).collect();
                (!open.is_empty() || !closed.is_empty()).then(|| self.render_workspace(group, &open, &closed, !query.is_empty(), cx))
            })
            .collect();

        island(cx)
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .child(header)
            .child(toolbar)
            .child(v_flex().id("sidebar-body").flex_1().min_h_0().overflow_y_scroll().px_3().py_2().gap_2().children(sections))
    }

    fn render_workspace(
        &self,
        group: &GroupVm,
        open: &[&SessionVm],
        closed: &[&SessionVm],
        filtering: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (fg, muted, hover) = (t.fg, t.fg_muted, t.fill_soft);
        let selected_inside = closed.iter().any(|s| self.selected_session.as_ref() == Some(&s.id));
        let fold_open = filtering || selected_inside || self.fold_open.contains(&group.id);
        let shown = if filtering { closed.len() } else { CLOSED_SHOWN.min(closed.len()) };
        let group_id = group.id.clone();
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
            .children(open.iter().map(|session| self.render_session(session, cx)))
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
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(&group_id, cx)))
                        .child(lucide(if fold_open { Lucide::ChevronDown } else { Lucide::ChevronRight }, 12.0, cx))
                        .child(format!("Closed · {}", closed.len())),
                )
            })
            .when(fold_open, |el| el.children(closed.iter().take(shown).map(|session| self.render_session(session, cx))))
    }

    fn render_session(&self, session: &SessionVm, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let selected = self.selected_session.as_ref() == Some(&session.id);
        let dot = match session.status {
            Status::Ready => t.status_success,
            Status::Running => t.status_info,
            Status::NeedsApproval => t.status_warning,
            Status::Waiting => t.fg_subtle,
        };
        let (fg, muted, wash) = (t.fg, t.fg_muted, t.selected_wash);
        let (hover, warn) = (t.fill_soft, t.tone_warning);

        let id = session.id.clone();
        h_flex()
            .id(session.id.clone())
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select_session(id.clone(), cx)))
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
            .when(session.pending_count > 0, |el| el.child(pill(session.pending_count.to_string(), warn.bg, warn.fg)))
    }
}
