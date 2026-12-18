//! The transcript view: owns the items and hands each visible row to the Kit `MessageScroller`, which
//! does the virtualisation, tail following and the jump-to-latest button.

use std::collections::HashSet;

use gpui::prelude::*;
use gpui::{px, Context, Entity, IntoElement, Render, Task, Window};
use gpui_component::message_scroller::{MessageScroller, MessageScrollerState};

use super::generator::Generator;
use super::live::LiveState;
use super::model::Item;
use super::row;
use super::stream::{Growing, StreamConfig};
use crate::theme::Tokens;

/// Room kept under the last row for the floating composer, so the newest row is never covered.
const COMPOSER_RESERVE: f32 = 116.0;
/// A rough row height, so the scrollbar is sized for the whole history before rows are measured.
const ESTIMATED_ROW: f32 = 96.0;
pub const HISTORY: usize = 10_000;

pub struct Transcript {
    pub(super) items: Vec<Item>,
    pub(super) scroller: Entity<MessageScrollerState>,
    pub(super) generator: Generator,
    pub(super) growing: Option<Growing>,
    pub(super) config: StreamConfig,
    pub(super) expanded: HashSet<u64>,
    /// Set when the list shows a real host session; the synthetic generator and its timers are then idle.
    pub(super) live: Option<LiveState>,
    /// Dropping a task cancels it, so the timers stop with the view (and therefore with the window).
    pub(super) timers: Vec<Task<()>>,
}

impl Transcript {
    /// The FUG-380 synthetic transcript (`FUGUE_DEMO=1`).
    pub fn demo(cx: &mut Context<Self>) -> Self {
        let mut generator = Generator::new();
        let items = generator.history(HISTORY);
        let mut this = Self::build(items, generator, None, cx);
        this.start_timers(cx);
        this
    }

    pub(super) fn build(items: Vec<Item>, generator: Generator, live: Option<LiveState>, cx: &mut Context<Self>) -> Self {
        let scroller = cx.new(|cx| MessageScrollerState::new(items.len(), cx).with_uniform_item_height(px(ESTIMATED_ROW)));
        cx.observe(&scroller, |_, _, cx| cx.notify()).detach();
        Self {
            items,
            scroller,
            generator,
            growing: None,
            config: StreamConfig::from_env(),
            expanded: HashSet::new(),
            live,
            timers: Vec::new(),
        }
    }

    /// Appends the user's message and follows the tail again, as sending does in a chat.
    pub fn send(&mut self, text: String, cx: &mut Context<Self>) {
        let item = self.generator.user(text);
        self.items.push(item);
        self.scroller.update(cx, |scroller, cx| {
            scroller.append(1, cx);
            scroller.scroll_to_end(cx);
        });
        cx.notify();
    }

    pub(super) fn toggle(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        if let Some(ix) = self.items.iter().rposition(|item| item.id == id) {
            self.scroller.update(cx, |scroller, cx| {
                scroller.remeasure_items(ix..ix + 1, cx);
            });
        }
        cx.notify();
    }
}

impl Render for Transcript {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let canvas_bg = Tokens::of(cx).canvas_bg;
        let this = cx.weak_entity();
        let scroller = MessageScroller::new("transcript", self.scroller.clone(), move |ix, _, cx| {
            let Some((item, expanded)) =
                this.read_with(cx, |t, _| t.items.get(ix).map(|item| (item.clone(), t.expanded.contains(&item.id)))).ok().flatten()
            else {
                return gpui::div().into_any_element();
            };
            if ix < super::live::NEAR_TOP_ROWS {
                // Painting a row near the top means the reader is close to the oldest loaded item.
                let this = this.clone();
                cx.defer(move |cx| {
                    this.update(cx, |t, cx| t.request_older(cx)).ok();
                });
            }
            let on_toggle = {
                let (this, id) = (this.clone(), item.id);
                move |cx: &mut gpui::App| {
                    this.update(cx, |t, cx| t.toggle(id, cx)).ok();
                }
            };
            row::render(&item, expanded, on_toggle, cx)
        })
        .with_list_style(gpui::StyleRefinement::default().pb(px(COMPOSER_RESERVE)).px(px(20.0)))
        .with_row_style(gpui::StyleRefinement::default().pb(px(0.0)))
        .with_bottom_fade(canvas_bg);
        let message = self.live.as_ref().and_then(|live| live.message(self.items.is_empty()));
        let body = match message {
            Some(text) => super::live::centered(text, cx).into_any_element(),
            None => scroller.into_any_element(),
        };
        let locked = self.live.as_ref().is_some_and(|live| live.locked);
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .when(locked, |el| el.child(super::live::locked_banner(cx)))
            .child(gpui::div().flex_1().min_h_0().child(body))
    }
}
