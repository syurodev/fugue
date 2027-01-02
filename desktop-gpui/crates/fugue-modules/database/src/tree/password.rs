//! The password of a connection that saves none, typed when a read needs it. It goes from the masked field to the
//! store as a secret, and the field is emptied; it is never kept or logged here.
//!
//! What to keep: a password goes only to the server the dialog named. The host takes it for the connection's id,
//! so a record saved elsewhere while the dialog was open is compared with the one it was asked for.

use fugue_store::{DbAuth, DbConnection, DbSecrets, DbSslMode, SecretText};
use gpui::prelude::*;
use gpui::{div, App, Context, Entity, IntoElement, SharedString, Task, WeakEntity, Window};
use gpui_component::input::InputState;
use gpui_component::v_flex;
use ui_kit::{open_dialog, px, shown_file_name, text_input, ControlSize, DialogSpec, Tokens, TEXT_SM};

use super::DatabaseTree;
use crate::form::secret_of;
use crate::secret_state::still_the_server;
use crate::validate::secret_too_long;

const MOVED: &str = "This connection changed since you were asked, so nothing was sent. Cancel and try again.";

/// Where the password goes, as the dialog says it.
fn server(record: &DbConnection) -> String {
    let host = shown_file_name(&record.host);
    match record.user.is_empty() {
        true => format!("{host}:{}", record.port),
        false => format!("{}@{host}:{}", shown_file_name(&record.user), record.port),
    }
}

/// Whether the connection signs with a client key, which may have a passphrase of its own.
fn takes_key(record: &DbConnection) -> bool {
    record.auth == DbAuth::UserPassword && record.ssl_mode != DbSslMode::Disable && !record.ssl_key_path.is_empty()
}

fn field(label: SharedString, input: &Entity<InputState>, busy: bool, cx: &App) -> impl IntoElement {
    let muted = Tokens::of(cx).fg_muted;
    let words = div().text_size(px(TEXT_SM)).text_color(muted).child(label.clone());
    let typed = text_input(input, ControlSize::Default).disabled(busy).aria_label(label);
    v_flex().w_full().gap_1().child(words).child(typed)
}

/// `record` is the connection as it is when asked.
pub(crate) fn ask(
    store: Entity<fugue_store::DatabaseStore>,
    tree: WeakEntity<DatabaseTree>,
    workspace: String,
    record: DbConnection,
    window: &mut Window,
    cx: &mut Context<DatabaseTree>,
) {
    ask_with(
        store,
        workspace,
        record,
        move |ticket, ws, cx| {
            tree.update(cx, |tree, _| {
                tree.writes.insert(ticket, ws);
            })
            .ok();
        },
        window,
        cx,
    );
}

/// Shared password dialog reused by both the tree and table tabs.
pub(crate) fn ask_with(
    store: Entity<fugue_store::DatabaseStore>,
    workspace: String,
    record: DbConnection,
    on_ticket: impl Fn(u64, String, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (takes_key, id) = (takes_key(&record), record.id.clone());
    let mut masked = || cx.new(|cx| InputState::new(window, cx).masked(true));
    let (password, key) = (masked(), masked());
    let label = SharedString::from(format!("Password for {}", shown_file_name(&record.name)));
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
        .message(format!("It goes to {} and is not saved.", server(&record)))
        .changed(move |cx| filled(&a, cx) || filled(&b, cx))
        .ready(move |cx| filled(&ready_a, cx) || filled(&ready_b, cx))
        .composing(move |cx| compose_a.read(cx).is_composing() || compose_b.read(cx).is_composing());
    let submit = move |window: &mut Window, cx: &mut App| -> Task<Result<(), SharedString>> {
        // What the host would refuse is said before anything is sent, and the text stays to be corrected.
        let bytes = |input: &Entity<InputState>, cx: &App| input.read(cx).text().len();
        if let Some(why) = secret_too_long(bytes(&password, cx)).or_else(|| secret_too_long(bytes(&key, cx))) {
            return Task::ready(Err(why.into()));
        }
        let typed = |input: &Entity<InputState>, cx: &App| Some(secret_of(input, cx)).filter(|secret: &SecretText| !secret.is_empty());
        let secrets = DbSecrets { password: typed(&password, cx), key_password: typed(&key, cx), pending_id: String::new() };
        // `None`: the server is not the one the dialog named, or the record is not there any more.
        let same = store.read(cx).state().detailed(&workspace, &id).is_some_and(|now| still_the_server(&record, now));
        let sent = same.then(|| store.update(cx, |store, cx| store.provide_password(&workspace, &id, secrets, cx)));
        if let Some(Ok(ticket)) = &sent {
            on_ticket(*ticket, workspace.clone(), cx);
        }
        // Nothing was sent, so the fields keep what they hold.
        if let Some(Err(failure)) = &sent {
            return Task::ready(Err(failure.message.into()));
        }
        for input in [&password, &key] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        Task::ready(match sent {
            None => Err(MOVED.into()),
            _ => Ok(()),
        })
    };
    open_dialog(spec, submit, window, cx);
}
