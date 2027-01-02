//! The form's layout: header, tabs, the scrolled tab with the test under it, and the test's button at the foot.
//! The slot may be narrow, so the width the form was given says whether fields share a row.

use fugue_store::DbWithheld;
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Entity, KeyDownEvent, Render, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{px, scale, scrollbar_for, watch_width, Banner, BannerTone, SegmentedTabs, TabItem, Tokens};

use super::Form;
use crate::fields::Tab;
use crate::validate::warnings;
use crate::words::withheld_form;

const DELETED: &str = "This connection was deleted. Your changes cannot be saved to it.";
const CHANGED: &str = "This connection was changed elsewhere. Saving replaces it.";

/// Under this width, in design pixels, fields stand one under the other.
const STACK_BELOW: f32 = 480.0;
/// The widest the form is drawn, in the middle of a wider slot.
const FORM_MAX_W: f32 = 640.0;

const TABS: [(Tab, &str, &str); 4] = [
    (Tab::General, "database-tab-general", "General"),
    (Tab::Security, "database-tab-security", "SSH & SSL"),
    (Tab::Schemas, "database-tab-schemas", "Schemas"),
    (Tab::Advanced, "database-tab-advanced", "Advanced"),
];

/// A fixed part of the form, as wide as the fields under it.
fn centred(part: AnyElement) -> impl IntoElement {
    div().w_full().flex_shrink_0().pr_1p5().child(div().w_full().max_w(px(FORM_MAX_W)).mx_auto().child(part))
}

fn keep_width(form: Entity<Form>) -> impl IntoElement {
    watch_width(move |width, cx| {
        let width = width.as_f32() / scale();
        let changed = (form.read(cx).width - width).abs() > 0.5;
        if changed {
            form.update(cx, |form, cx| {
                form.width = width;
                cx.notify();
            });
        }
        changed
    })
}

impl Form {
    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        // A tab that holds a shown error says so with a mark.
        let wrong: Vec<Tab> = self.found.iter().filter(|(field, _)| self.error(*field).is_some()).map(|(field, _)| field.tab()).collect();
        let items = TABS.map(|(tab, id, label)| {
            let item = TabItem::new(tab, id, label);
            if wrong.contains(&tab) {
                item.icon(Lucide::CircleAlert).tooltip("This tab has a setting to correct")
            } else if self.marked_tab(tab) {
                item.icon(Lucide::Bot).tooltip("This tab has a setting the agent filled")
            } else {
                item
            }
        });
        let pick = cx.listener(|this, tab: &Tab, _, cx| this.show_tab(*tab, cx));
        h_flex().w_full().px_3().pb_2().child(SegmentedTabs::new("database-tabs", items, self.tab, pick)).into_any_element()
    }

    /// What is said over every tab: what became of the record, how the last action failed and what the settings
    /// risk.
    fn notices(&self, cx: &gpui::App) -> Vec<AnyElement> {
        let mut states: Vec<(BannerTone, SharedString)> = Vec::new();
        if let Some(why) = self.store.read(cx).state().withheld(&self.workspace.0) {
            let tone = if why == DbWithheld::Loading { BannerTone::Info } else { BannerTone::Warning };
            states.push((tone, withheld_form(why).into()));
        }
        if self.said_gone() {
            states.push((BannerTone::Danger, DELETED.into()));
        } else if self.changed_elsewhere && self.draft.is_dirty(&self.base) {
            states.push((BannerTone::Warning, CHANGED.into()));
        }
        let banner = |(tone, text): (BannerTone, SharedString)| Banner::new(tone, text).into_any_element();
        let failed = self.failure.clone().map(|message| {
            let said = banner((BannerTone::Danger, message));
            div().child(said).debug_selector(|| "database-form-failure".into()).into_any_element()
        });
        let risks = warnings(&self.draft).into_iter().map(|text| (BannerTone::Warning, text.into()));
        states.into_iter().map(banner).chain(failed).chain(risks.map(banner)).collect()
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stacked = self.width > 0.0 && self.width < STACK_BELOW;
        self.sync_paths(cx);
        let header = self.header(stacked, cx);
        let tabs = self.tabs(cx);
        let notices = self.notices(cx);
        let tab = match self.tab {
            Tab::General => self.general(stacked, cx),
            Tab::Security => self.security(stacked, cx),
            Tab::Schemas => self.schemas(cx),
            Tab::Advanced => self.advanced(),
        };
        let line = Tokens::of(cx).border_subtle;
        let column = v_flex().w_full().max_w(px(FORM_MAX_W)).mx_auto().gap_3().px_3().pt_1().pb_4();
        let column = column.children(notices).child(tab).children(self.test_panel(cx));
        // The room on the right is the scrollbar's, which lies over the fields; the fixed parts keep it too.
        let column = div().w_full().pr_1p5().child(column);
        let body = div().id("database-form-body").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(column);
        v_flex()
            .size_full()
            .min_h_0()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.back(window, cx);
                }
            }))
            .child(keep_width(cx.entity()))
            .child(centred(header))
            .child(centred(tabs))
            .child(div().flex_1().min_h_0().child(scrollbar_for(body, &self.scroll).h_full()))
            .child(div().w_full().flex_shrink_0().border_t_1().border_color(line).child(centred(self.footer(cx))))
            .child(self.menu.clone())
    }
}
