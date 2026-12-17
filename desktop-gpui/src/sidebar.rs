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
use crate::sample_data::{Env, Session, Status, Workspace, SESSIONS, WORKSPACES};
use crate::theme::{Tokens, RADIUS_MD, RADIUS_SM};
use crate::widgets::{icon_button, lucide, no_click, ICON_SM};
use crate::AppFrame;

pub const SIDEBAR_WIDTH: f32 = 240.0;

fn pill(label: impl Into<SharedString>, bg: Hsla, fg: Hsla) -> Tag {
    Tag::custom(bg, fg, Hsla::transparent_black()).rounded_full().xsmall().px(px(6.0)).text_size(px(11.0)).child(label.into())
}

fn env_badge(workspace: &Workspace, cx: &App) -> Tag {
    let t = Tokens::of(cx);
    let tone = match workspace.env {
        Env::Dev => crate::theme::Tone { bg: t.fill_soft, fg: t.fg },
        Env::Stg => t.tone_warning,
        Env::Prod => t.tone_danger,
    };
    pill(workspace.branch, tone.bg, tone.fg)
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

        let sections = WORKSPACES.iter().filter_map(|workspace| {
            let sessions: Vec<&Session> = SESSIONS
                .iter()
                .filter(|s| s.workspace_id == workspace.id)
                .filter(|s| query.is_empty() || s.title.to_lowercase().contains(&query) || s.status_line().contains(&query))
                .collect();
            (!sessions.is_empty()).then(|| self.render_workspace(workspace, &sessions, cx))
        });

        island(cx)
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .child(header)
            .child(toolbar)
            .child(v_flex().id("sidebar-body").flex_1().min_h_0().overflow_y_scroll().px_3().py_2().gap_2().children(sections))
    }

    fn render_workspace(&self, workspace: &Workspace, sessions: &[&Session], cx: &App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let fg = t.fg;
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
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(SharedString::from(workspace.name)),
                            ),
                    )
                    .child(env_badge(workspace, cx)),
            )
            .children(sessions.iter().map(|session| self.render_session(session, cx)))
    }

    fn render_session(&self, session: &Session, cx: &App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let selected = session.id == self.selected_session;
        let dot = match session.status {
            Status::Ready => t.status_success,
            Status::Running => t.status_info,
            Status::NeedsApproval => t.status_warning,
        };
        let (fg, muted, wash) = (t.fg, t.fg_muted, t.selected_wash);
        let hover = t.fill_soft;

        h_flex()
            .id(session.id)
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
                    v_flex()
                        .min_w_0()
                        .child(div().text_size(px(13.0)).text_color(fg).truncate().child(SharedString::from(session.title)))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .text_size(px(11.0))
                                .text_color(muted)
                                .child(div().size(px(6.0)).flex_shrink_0().rounded_full().bg(dot))
                                .child(div().truncate().child(SharedString::from(session.status_line()))),
                        ),
                ),
            )
            .when(session.pending_count > 0, |el| el.child(pill(session.pending_count.to_string(), t.tone_warning.bg, t.tone_warning.fg)))
    }
}
