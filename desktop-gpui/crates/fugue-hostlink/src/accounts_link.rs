//! The accounts side of the link thread (FUG-390): the commands the Accounts module sends, the `quota` and
//! `login` topics followed for as long as a connection lives, and the answers to the calls. It is the model
//! for a module's link code: one command enum, one update enum (`AccountsUpdate` in `accounts.rs`), one
//! `follow_topics` that adds the module's topics, one `dispatch` that runs a command on its own task.

use super::accounts::{login_change, quota_change, AccountsUpdate, LoginCode, RpcFailure};
use super::client::HostClient;
use super::subscriptions::{Flow, Handler, Subscriptions};
use super::topics::{TOPIC_LOGIN, TOPIC_QUOTA};
use super::worker::Updates;
use super::Update;

/// What the Accounts module asks of the link. Each is a call the host answers; none waits on the UI thread.
pub enum AccountsCommand {
    /// Read the accounts as the host last observed them.
    List,
    /// Run the vendors' CLI probes. No vendor means every vendor.
    Check {
        vendors: Vec<String>,
    },
    StartLogin {
        vendor: String,
    },
    CancelLogin {
        vendor: String,
    },
    /// Relay a pasted code. `command_id` is reused across retries of the same attempt.
    SubmitCode {
        vendor: String,
        login_id: String,
        command_id: String,
        code: LoginCode,
    },
}

fn reply(updates: &Updates, update: AccountsUpdate) {
    updates.send(Update::Accounts(update));
}

/// Follows `quota` and `login` and reads the list once. A snapshot carries the whole state, so a dropped
/// message only needs the topic read again, which the subscription manager does.
pub fn follow_topics(subs: &mut Subscriptions<HostClient>, client: &HostClient, updates: &Updates) {
    for (topic, read) in [(TOPIC_QUOTA, quota_change as fn(_) -> _), (TOPIC_LOGIN, login_change)] {
        let sink = updates.clone();
        subs.add(
            topic,
            Handler::new(
                move |message| match read(message) {
                    Some(update) => sink.accounts(update),
                    None => Flow::Continue,
                },
                || {},
            ),
        );
    }
    dispatch(client, updates, AccountsCommand::List);
}

/// Runs a command on its own task and reports its answer. The code of `SubmitCode` is dropped, and with it
/// overwritten, as soon as the call returns.
pub fn dispatch(client: &HostClient, updates: &Updates, command: AccountsCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    tokio::spawn(async move {
        let update = match command {
            AccountsCommand::List => AccountsUpdate::Listed(client.list_accounts().await.map_err(RpcFailure::from)),
            AccountsCommand::Check { vendors } => {
                let result = client.check_accounts(&vendors).await.map_err(RpcFailure::from);
                AccountsUpdate::Checked { vendors, result }
            }
            AccountsCommand::StartLogin { vendor } => {
                let result = client.start_login(&vendor).await.map_err(RpcFailure::from);
                AccountsUpdate::LoginStarted { vendor, result }
            }
            AccountsCommand::CancelLogin { vendor } => {
                let result = client.cancel_login(&vendor).await.map_err(RpcFailure::from);
                AccountsUpdate::LoginCancelled { vendor, result }
            }
            AccountsCommand::SubmitCode { vendor, login_id, command_id, code } => {
                let result = client.submit_login_code(&command_id, &login_id, &code).await.map_err(RpcFailure::from);
                drop(code);
                AccountsUpdate::CodeSubmitted { vendor, login_id, result }
            }
        };
        reply(&updates, update);
    });
}

/// While there is no connection a command cannot run; the UI is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: AccountsCommand) {
    let failure = || RpcFailure { code: "unavailable".to_owned() };
    let update = match command {
        AccountsCommand::List => AccountsUpdate::Listed(Err(failure())),
        AccountsCommand::Check { vendors } => AccountsUpdate::Checked { vendors, result: Err(failure()) },
        AccountsCommand::StartLogin { vendor } => AccountsUpdate::LoginStarted { vendor, result: Err(failure()) },
        AccountsCommand::CancelLogin { vendor } => AccountsUpdate::LoginCancelled { vendor, result: Err(failure()) },
        AccountsCommand::SubmitCode { vendor, login_id, .. } => AccountsUpdate::CodeSubmitted { vendor, login_id, result: Err(failure()) },
    };
    reply(updates, update);
}
