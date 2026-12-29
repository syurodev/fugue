Databases the Go host wrote, kept because nothing can make them once it is gone. Every value is made up; the keyring
is the cheap one of the tests (`master-pw`). Both were made by the Go code of commit 0bdbc5a3 (`generator*.go.txt`).

`database.fixture`: what the ported modules store. The Rust tests named `go_written` read it. The scripted vendor stored
no raw payload (`raw_payload_id` is empty everywhere) and no approval item: an approval is the `ApprovalDecided` event
and its payload.

`unported.fixture`: what the modules not ported yet store. No Rust test reads it yet.

| Table | What is in it |
|---|---|
| `argocd_profiles` | one global profile with an API token, agent access `read`, one default project |
| `secret_records` | the token of that profile |
| `apiclient_active_environments` | environment `local` for the workspace `contract-ws-1` |
| `apiclient_secret_bindings` | variable `token` of that environment approved for the global secret `go-api-token` |
| `apiclient_history` | one GET of a local server answered 200, sealed |
| `credential_accounts` | an Anthropic API key (`go-api-key-value`) with one usage window, and a ChatGPT sign-in |
| `team_records`, `team_tasks` | a proposed team `go-team` with one lead task, sealed plan and spec |
| `team_task_events` | its proposal and the creation of the task |
| `team_mailbox_messages` | one direct message to the lead, pending |
| `team_channel_messages` | the plan line of the channel |
| `workspaces`, `vault_meta`, `schema_migrations`, `exec_host` | what every database has |

Not in either fixture, because no client call and no store call of the harness makes it with little work: Codex and agy
sessions (the same `vendor_*` tables, with another `vendor` and their own resume handles and item metadata), the
execution store (`exec_runs` and after), `work_items*`, pull request links, team runs past the proposal, team timers,
database history, ArgoCD sign-in sessions.
