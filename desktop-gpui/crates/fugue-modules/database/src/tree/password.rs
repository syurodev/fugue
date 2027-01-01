//! The password of a connection that saves none, typed when a read needs it. It goes from the masked field to the
//! store as a secret, and the field is emptied; it is never kept or logged here.

use fugue_store::{DbAuth, DbConnection, DbSecrets, DbSslMode, SecretText};
use gpui::prelude::*;
use gpui::{div, App, Context, Entity, IntoElement, SharedString, Task, WeakEntity, Window};
use gpui_component::input::InputState;
use gpui_component::v_flex;
use ui_kit::{open_dialog, px, shown_file_name, text_input, ControlSize, DialogSpec, Tokens, TEXT_SM};

use super::DatabaseTree;
use crate::form::secret_of;

/// Whether the connection signs with a client key, which may have a passphrase of its own.
pub(crate) fn takes_key(record: &DbConnection) -> bool {
    record.auth == DbAuth::UserPassword && record.ssl_mode != DbSslMode::Disable && !record.ssl_key_path.is_empty()
}

fn field(label: SharedString, input: &Entity<InputState>, busy: bool, cx: &App) -> impl IntoElement {
    let muted = Tokens::of(cx).fg_muted;
    let words = div().text_size(px(TEXT_SM)).text_color(muted).child(label.clone());
    let typed = text_input(input, ControlSize::Default).disabled(busy).aria_label(label);
    v_flex().w_full().gap_1().child(words).child(typed)
}

pub(crate) fn ask(
    tree: WeakEntity<DatabaseTree>,
    (workspace, id): (String, String),
    name: &str,
    takes_key: bool,
    window: &mut Window,
    cx: &mut Context<DatabaseTree>,
) {
    let mut masked = || cx.new(|cx| InputState::new(window, cx).masked(true));
    let (password, key) = (masked(), masked());
    let label = SharedString::from(format!("Password for {}", shown_file_name(name)));
    let (typed, passphrase) = (password.clone(), key.clone());
    let body = move |busy: bool, _: &mut Window, cx: &mut App| {
        let column = v_flex().w_full().gap_3().child(field(label.clone(), &typed, busy, cx));
        let second = takes_key.then(|| field("Key passphrase, if it has one".into(), &passphrase, busy, cx));
        column.children(second).into_any_element()
    };
    let filled = |input: &Entity<InputState>, cx: &App| input.read(cx).text().len() > 0;
    let (a, b) = (password.clone(), key.clone());
    let (ready_a, ready_b) = (password.clone(), key.clone());
    let (compose_a, compose_b) = (password.clone(), key.clone());
    let spec = DialogSpec::form("Enter Password", "Connect", body)
        .message("It is used for this connection and is not saved.")
        .changed(move |cx| filled(&a, cx) || filled(&b, cx))
        .ready(move |cx| filled(&ready_a, cx) || filled(&ready_b, cx))
        .composing(move |cx| compose_a.read(cx).is_composing() || compose_b.read(cx).is_composing());
    let submit = move |window: &mut Window, cx: &mut App| -> Task<Result<(), SharedString>> {
        let typed = |input: &Entity<InputState>, cx: &App| Some(secret_of(input, cx)).filter(|secret: &SecretText| !secret.is_empty());
        let secrets = DbSecrets { password: typed(&password, cx), key_password: typed(&key, cx), pending_id: String::new() };
        let sent = tree.update(cx, |tree, cx| {
            let sent = tree.store.update(cx, |store, cx| store.provide_password(&workspace, &id, secrets, cx));
            sent.map(|ticket| {
                tree.writes.insert(ticket);
            })
        });
        match sent {
            // Nothing was sent, so the fields keep what they hold.
            Ok(Err(failure)) => Task::ready(Err(failure.message.into())),
            _ => {
                for input in [&password, &key] {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                }
                Task::ready(Ok(()))
            }
        }
    };
    open_dialog(spec, submit, window, cx);
}
