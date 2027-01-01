//! The connection test: the button at the foot of the form, and the steps and their result under the tab. The
//! server's words are untrusted and drawn as plain text, with what would reorder a line written out.

use fugue_store::{DbStatus, DbStep, DbTestStep};
use gpui::prelude::*;
use gpui::{div, AnyElement, Context};
use gpui_component::{h_flex, v_flex, Disableable as _};
use ui_kit::{button, panel_card, px, shown_file_name, Banner, BannerTone, ButtonKind, CheckRow, ControlSize, Tokens, TEXT_BODY, TEXT_SM};

use super::Form;
use crate::steps::{label, lines};

impl Form {
    pub(super) fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let (muted, line) = (t.fg_muted, t.border_subtle);
        let running = self.testing(cx);
        let action = if running {
            button("database-test-cancel", "Cancel Test", ButtonKind::Secondary, ControlSize::Default).on_click(cx.listener(
                |this, _, _, cx| {
                    this.drop_test(cx);
                    cx.notify();
                },
            ))
        } else {
            let locked = self.store.read(cx).state().is_withheld(&self.workspace.0);
            button("database-test", "Test Connection", ButtonKind::Secondary, ControlSize::Default)
                .disabled(locked)
                .on_click(cx.listener(|this, _, window, cx| this.test(window, cx)))
        };
        h_flex()
            .w_full()
            .flex_shrink_0()
            .flex_wrap()
            .gap_3()
            .items_center()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(line)
            .child(action)
            .child(div().min_w_0().text_size(px(TEXT_SM)).text_color(muted).child("Tests what the form shows. Nothing is saved."))
            .into_any_element()
    }

    /// The run of this form's test, if there is one.
    pub(super) fn test_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let test = self.test.as_ref()?;
        let run = self.store.read(cx).state().test_run().filter(|run| run.ticket() == test.ticket)?;
        let running = *run.status() == DbStatus::Loading;
        let call_failed = match run.status() {
            DbStatus::Failed(failure) => Some(failure.message),
            _ => None,
        };
        let reported: Vec<DbTestStep> = run.steps().to_vec();
        let steps: &[DbStep] = &test.steps;
        let rows = lines(steps, &reported, running)
            .into_iter()
            .enumerate()
            .map(|(ix, line)| CheckRow::new(("database-step", ix), label(line.step), line.state).note(line.note));
        let result = run.result();
        let summary = match result {
            Some(result) if result.ok => {
                let version = shown_file_name(&result.server_version);
                let words = if version.is_empty() { "Connected.".to_owned() } else { format!("Connected. Server {version}.") };
                Some(Banner::new(BannerTone::Success, words))
            }
            Some(_) => Some(Banner::new(BannerTone::Danger, "The test failed. See the step above.")),
            None => call_failed.map(|message| Banner::new(BannerTone::Danger, message)),
        };
        let said = result.filter(|result| !result.ok && !result.server_message.is_empty()).map(|result| plain(&result.server_message));
        let t = Tokens::of(cx);
        let (fg, muted) = (t.fg, t.fg_muted);
        let heading = if running { "Testing\u{2026}" } else { "Connection Test" };
        let said = said.map(|message| {
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(div().text_size(px(TEXT_SM)).text_color(muted).child("The server said:"))
                .child(div().w_full().min_w_0().text_size(px(TEXT_SM)).text_color(fg).child(message))
        });
        Some(
            panel_card(cx)
                .child(div().text_size(px(TEXT_BODY)).text_color(fg).child(heading))
                .child(v_flex().w_full().gap_1().children(rows))
                .children(summary)
                .children(said)
                .into_any_element(),
        )
    }
}

/// A server's message as it is drawn: its lines kept, and nothing in it that could turn a line round.
fn plain(message: &str) -> String {
    message.lines().map(shown_file_name).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_message_keeps_its_lines_and_nothing_that_turns_them_round() {
        assert_eq!(plain("FATAL: no\r\nhint \u{202e}txt"), "FATAL: no\nhint \\u{202e}txt");
    }
}
