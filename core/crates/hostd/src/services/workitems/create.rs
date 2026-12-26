//! `CreateLocalWorkItem`: a command runs once, and a retry is answered with the item the first
//! attempt made, as it is now. A retry that comes while the first runs waits for it. A creation
//! runs to its end even if its caller goes away, so that the retry finds it.
//!
//! Callers: `rpc`.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_rpc::{RpcError, RpcResult};
use fugue_vault::Snapshot;
use fugue_workitems::{CreateLocalInput, StatusCategory, WorkItem};
use tokio::sync::watch;

use super::rpc::refused;
use super::wire::{self, invalid};
use super::WorkItemHost;
use crate::errors::rpc_error;
use crate::services::dedup::{fingerprint, Fingerprint};

/// The finished commands that are remembered.
const REMEMBERED: usize = 1024;

/// What the first attempt of a command came to: the item it made.
type Outcome = Option<Result<String, RpcError>>;

struct Command {
    request: Fingerprint,
    outcome: watch::Receiver<Outcome>,
}

#[derive(Default)]
struct Kept {
    commands: HashMap<Fingerprint, Command>,
    /// The ones that made an item, oldest first.
    made: VecDeque<Fingerprint>,
}

/// The commands that run and the ones that are remembered. Only hashes are kept of an id and of
/// a request.
#[derive(Default)]
pub(super) struct Creates(Mutex<Kept>);

enum Begun {
    /// The command is running or ran.
    Again(watch::Receiver<Outcome>),
    First(watch::Sender<Outcome>),
}

impl Creates {
    fn begin(&self, id: Fingerprint, request: Fingerprint) -> RpcResult<Begun> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(command) = kept.commands.get(&id) {
            if command.request != request {
                return Err(invalid("command_id was already used for a different create work item command"));
            }
            // One whose task ended without an outcome is run again.
            if command.outcome.has_changed().is_ok() || command.outcome.borrow().is_some() {
                return Ok(Begun::Again(command.outcome.clone()));
            }
        }
        let (tell, outcome) = watch::channel(None);
        kept.commands.insert(id, Command { request, outcome });
        Ok(Begun::First(tell))
    }

    /// A command that failed is forgotten: its id is free for another attempt.
    fn end(&self, id: Fingerprint, tell: &watch::Sender<Outcome>, outcome: Result<String, RpcError>) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match outcome {
            Ok(_) => {
                kept.made.push_back(id);
                while kept.made.len() > REMEMBERED {
                    if let Some(oldest) = kept.made.pop_front() {
                        kept.commands.remove(&oldest);
                    }
                }
            }
            Err(_) => {
                kept.commands.remove(&id);
            }
        }
        tell.send_replace(Some(outcome));
    }
}

fn lost() -> RpcError {
    rpc_error(&Error::new(Code::Internal, "create local work item"))
}

async fn awaited(mut outcome: watch::Receiver<Outcome>) -> RpcResult<String> {
    let ended = outcome.wait_for(Option::is_some).await.map_err(|_| lost())?.clone();
    ended.ok_or_else(lost)?
}

async fn make(host: &WorkItemHost, input: CreateLocalInput) -> RpcResult<WorkItem> {
    if input.workspace_id.trim().is_empty() {
        return Err(invalid("workspace_id is required"));
    }
    let workspace = host.workspaces.loaded_now(&input.workspace_id).await.map_err(|err| rpc_error(&err))?;
    let input = CreateLocalInput { workspace_name: workspace.name, key_prefix_override: workspace.config.tasks_key_prefix, ..input };
    host.items.create_local_item(input).await.map_err(|err| refused("create local work item", err))
}

async fn answer(host: &WorkItemHost, under: &Snapshot, item: &WorkItem) -> pb::CreateLocalWorkItemResponse {
    let mut response = pb::CreateLocalWorkItemResponse::default();
    let mask = host.mask().await;
    *response.item.get_or_insert_default() = host.masked(under, &*mask, |mask| wire::item(item, mask));
    response
}

pub(super) async fn create(host: Arc<WorkItemHost>, req: pb::CreateLocalWorkItemRequest) -> RpcResult<pb::CreateLocalWorkItemResponse> {
    let status = wire::status(req.status_category.as_known())?;
    if req.command_id.is_empty() {
        return Err(invalid("command_id is required"));
    }
    let word = status.map_or("", StatusCategory::as_str);
    let request = fingerprint(&[req.workspace_id.as_bytes(), req.title.as_bytes(), word.as_bytes()]);
    let id = fingerprint(&[req.command_id.as_bytes()]);
    let under = host.vault.snapshot();
    let tell = match host.creates.begin(id, request)? {
        Begun::First(tell) => tell,
        Begun::Again(outcome) => {
            let item_id = awaited(outcome).await?;
            let item = host.items.get_work_item(&item_id).await;
            return Ok(answer(&host, &under, &item.map_err(|err| refused("replay create local work item", err))?).await);
        }
    };
    let input =
        CreateLocalInput { workspace_id: req.workspace_id, title: req.title, status_category: status, ..CreateLocalInput::default() };
    let shown_by = Arc::clone(&host);
    let tasks = host.tasks.clone();
    let made = tasks.spawn(async move {
        let made = make(&host, input).await;
        host.creates.end(id, &tell, made.as_ref().map(|item| item.item_id.clone()).map_err(Clone::clone));
        made
    });
    let item = made.await.map_err(|_| lost())??;
    Ok(answer(&shown_by, &under, &item).await)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures::FutureExt;

    use super::*;
    use crate::services::served::{Host, Setup};

    fn print(text: &str) -> Fingerprint {
        fingerprint(&[text.as_bytes()])
    }

    fn first(creates: &Creates, id: &str) -> watch::Sender<Outcome> {
        match creates.begin(print(id), print("request")) {
            Ok(Begun::First(tell)) => tell,
            _ => panic!("{id} is not new"),
        }
    }

    fn remembered(creates: &Creates, id: &str) -> bool {
        matches!(creates.begin(print(id), print("request")), Ok(Begun::Again(_)))
    }

    #[test]
    fn a_command_is_kept_while_it_runs_and_after_it_made_an_item() {
        let creates = Creates::default();
        let tell = first(&creates, "a");
        assert!(remembered(&creates, "a"), "a retry waits for the first attempt");
        assert!(creates.begin(print("a"), print("other")).is_err());
        creates.end(print("a"), &tell, Ok("item".to_owned()));
        drop(tell);
        assert!(remembered(&creates, "a"));

        let failed = first(&creates, "b");
        creates.end(print("b"), &failed, Err(lost()));
        first(&creates, "b");

        // A task that ended without an outcome leaves the id free.
        drop(first(&creates, "c"));
        first(&creates, "c");
    }

    #[test]
    fn the_oldest_finished_command_is_forgotten() {
        let creates = Creates::default();
        let running = first(&creates, "running");
        for number in 0..=REMEMBERED {
            let id = number.to_string();
            let tell = first(&creates, &id);
            creates.end(print(&id), &tell, Ok(id.clone()));
        }
        assert!(remembered(&creates, "running"), "one that runs is never dropped");
        assert!(remembered(&creates, "1") && remembered(&creates, &REMEMBERED.to_string()));
        first(&creates, "0");
        drop(running);
    }

    #[tokio::test]
    async fn a_creation_runs_to_its_end_when_its_caller_goes_away() {
        let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
        let app = host.app().await;
        host.unlock(&app).await;
        let request = pb::CreateLocalWorkItemRequest {
            command_id: "c1".to_owned(),
            workspace_id: app.create_workspace("Work").await.id,
            title: "Left".to_owned(),
            ..Default::default()
        };
        let work = Arc::new(super::super::unregistered(&host.core));
        let mut live = host.core.hub.subscribe("workitems", None).await.unwrap();
        live.take_snapshot();
        // One poll, and the caller is gone.
        assert!(create(Arc::clone(&work), request.clone()).now_or_never().is_none());
        assert_eq!(host.core.work_items.len(), 1, "the host waits for it before it closes the store");
        // Only bounds a hang: the event is what is waited for.
        let Ok(Some(made)) = tokio::time::timeout(Duration::from_secs(30), live.next()).await else {
            panic!("the creation did not run on");
        };
        assert_eq!(made.kind, "work_item_created");
        let again = create(Arc::clone(&work), request).await.unwrap();
        let listed = work.items.list_work_items_page(Default::default()).await.unwrap().items;
        assert_eq!((listed.len(), listed[0].item_id.as_str()), (1, again.item.item_id.as_str()));
        host.stop().await;
    }
}
