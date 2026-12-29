# Error codes

Every error code that can reach a client through the Host API is listed here, either as public
(clients may rely on it) or as hidden on purpose (clients see only a generic failure), with a
reason. `TestErrorCodesPublished` fails when `internal/platform/errcode` declares a `Code`
constant that is in neither list, in both, or when this page names a code that does not exist.

Changing this file needs a review of what clients can rely on; hiding a code needs a reason.

## Public

| Code | Meaning |
| --- | --- |
| `invalid_argument` | The request is malformed or a value is out of range. |
| `not_found` | The named thing does not exist. |
| `already_exists` | The thing to create already exists. |
| `failed_precondition` | The system is not in a state that allows the operation. |
| `permission_denied` | The caller is not allowed to do this. |
| `unavailable` | A dependency is temporarily out of reach; retrying may help. |
| `canceled` | The operation was canceled by its caller. |
| `deadline_exceeded` | The operation took longer than its deadline. |
| `unsupported_version` | The client and the host share no Host API version; the typed detail names the host's supported versions. |
| `frame_too_large` | A stream frame exceeded the size limit. |
| `interaction.not_found` | The interaction request does not exist or is no longer available. |
| `interaction.already_answered` | The interaction request has already been answered. |
| `interaction.stale_incarnation` | The interaction request belongs to a previous host incarnation. |
| `interaction.option_not_offered` | The selected outcome or option was not offered. |
| `interaction.text_too_large` | The interaction answer text or deny note exceeds the size limit. |
| `workspace.not_found` | The workspace does not exist. |
| `workspace.already_exists` | The workspace already exists. |
| `workspace.config_invalid` | The workspace configuration is invalid; safe key and source position may be included. |
| `workspace.config_changed` | The workspace configuration changed since it was reviewed. |
| `workspace.config_unconfirmed` | The workspace configuration requires confirmation. |
| `workspace.root_invalid` | The workspace root is invalid. |
| `workspace.root_missing` | The workspace root is missing. |
| `workspace.path_denied` | The workspace path is not allowed. |
| `workspace.ownership_invalid` | Workspace ownership or permissions are invalid. |
| `workspace.config_too_large` | The workspace configuration exceeds the size limit. |
| `workspace.path_outside_root` | The requested path resolves outside the workspace's registered root. |
| `workspace.file_not_found` | The requested file does not exist inside the workspace root. |
| `workspace.file_too_large` | The requested file exceeds the 1 MiB read limit. |
| `workspace.not_text` | The requested file is not UTF-8 text. |
| `workspace.file_changed` | The file changed on disk since the version the save was based on; nothing was written. The error detail carries the current version. |
| `workspace.create_invalid` | Creating a file was refused: a new query file must be empty, have a plain name that ends in `.sql`, and lie outside hidden folders and `node_modules`, also after symlinks are resolved. |
| `workspace.file_exists` | Creating a file found something at the path (a file, a folder or a symlink); nothing was written. |
| `workspace.file_read_only` | The file is in a read-only root or a protected path (`.git`, credential directories, Fugue's own directories) and cannot be written. |
| `image.path_not_allowed` | The image path is outside the workspace roots and the user's temp files, or the temp file is not owned by the host user. |
| `image.not_found` | The image file does not exist. |
| `image.too_large` | The image file exceeds 10 MiB or its dimensions exceed the limit. |
| `image.unsupported_type` | The file is not a PNG, JPEG, GIF or WebP image. |
| `image.remote_not_in_session` | The address is not a remote image that a message of the session shows (as annotated: remote and allowed), so the host did not fetch it. |
| `image.remote_blocked` | The host refused to fetch a remote image: the address is not a public https one, or the host name, a redirect or the connection led to a private, loopback, link-local, CGNAT or multicast address, or there were more than 3 redirects. |
| `image.remote_failed` | The remote image could not be fetched: no connection, a timeout (10 seconds), a redirect without a target or a non-success status. |
| `image.remote_rate_limited` | Too many remote images were fetched for the session in a short time. |
| `vendor.unsupported` | The vendor or operation is not supported in this phase. |
| `vendor.session_not_found` | The vendor session does not exist or is not live. |
| `vendor.session_state` | The vendor session state does not allow the operation (busy, closed or not resumable). |
| `vendor.turn_not_active` | No vendor turn is running. |
| `vendor.delivery_unknown` | The vendor may have got the message: it did not answer a delivery and the session was stopped, the host ended before it recorded the delivery, or the vendor took the message and the host could not record it. Nothing is sent again by itself. |
| `vendor.capacity` | The host already runs the maximum number of vendor sessions. |
| `vendor.vault_locked` | The vault is locked; vendor sessions cannot start or take input. |
| `vendor.invalid_profile` | A session profile value is not allowed. |
| `vendor.unknown_command` | The /fugue: command is not available; it never reaches the vendor. |
| `vendor.command_unavailable` | The registered /fugue: command is not available yet; it never reaches the vendor. |
| `vendor.command_conflict` | The command_id was already used for a different command. |
| `vendor.workspace_mismatch` | The session is bound to the workspace root it was created in; resume cannot move it. |
| `vendor.invalid_mode` | The permission mode is not allowed for this vendor. |
| `vendor.mode_unsupported` | The vendor cannot change the permission mode of a running session. |
| `vendor.invalid_effort` | The reasoning effort is not one this model offers. |
| `vendor.effort_unsupported` | The vendor cannot change the reasoning effort of this running session. |
| `transcript.session_not_found` | The transcript session does not exist. |
| `transcript.item_not_found` | The transcript item does not exist in this session. |
| `transcript.item_not_openable` | The transcript item has no detail to open: its row does not open. |
| `vault.invalid_passphrase` | The vault passphrase or recovery key is invalid. |
| `vault.rate_limited` | Too many failed vault unlock attempts; wait before retrying. |
| `vault.not_configured` | The vault is not configured yet. |
| `vault.already_configured` | The vault is already configured. |
| `appstate.revision_conflict` | The app-state document changed under the caller's expected revision; the typed detail names the current one. |
| `appstate.invalid_document` | The layout or preferences document is not valid JSON with an integer `schema_version` >= 1. |
| `appstate.too_large` | The layout or preferences document exceeds its size limit. |
| `appstate.too_many_windows` | At most 16 windows can be saved. |
| `tasks.send_rate_limited` | The sibling send limit is reached (6 per agent and 30 per team per 10 minutes). |
| `tasks.team_not_found` | The team does not exist. |
| `tasks.task_not_found` | The team task does not exist in this team. |
| `tasks.team_ended` | The team has ended; its channel is read-only. |
| `tasks.post_too_large` | The channel post exceeds the 4 KiB limit. |
| `tasks.task_not_unknown` | The team task is not in the unknown state and cannot be recovered. |
| `tasks.task_not_done` | The team task is not done and cannot be followed up. |
| `tasks.task_not_running` | The team task is not active and cannot be stopped. |
| `tasks.task_not_restartable` | The team task is not stopped or failed and cannot be restarted. |
| `tasks.revision_conflict` | The team changed under the caller's expected revision; the typed detail names the current one. |
| `tasks.proposal_not_pending` | The team is not waiting for a decision, or the request is not its proposal card. |
| `tasks.proposal_choice_not_offered` | The card does not offer the chosen decision. |
| `tasks.proposal_edits_empty` | Approve with edits was chosen and the edits change nothing. |
| `tasks.proposal_model_required` | An edited role has no model. |
| `tasks.proposal_budget_invalid` | The max agents is outside 0 to 64 or the deadline outside 0 to 604800 seconds. |
| `tasks.proposal_task_unknown` | An edit names a task or role the proposal does not have, or edits the lead. |
| `tasks.proposal_repo_invalid` | A repository is not one the host listed, or an agent still has none under a root that is not a repository. |
| `tasks.proposal_added_invalid` | An added agent has no role or goal, or the proposal has no lead to add it under. |
| `tasks.proposal_value_invalid` | An effort, model, work item key or base branch in the edits is not acceptable. |
| `tasks.proposal_too_large` | The edit document exceeds 16 KiB or the note exceeds 4 KiB. |
| `secrets.not_found` | The requested secret does not exist. |
| `secrets.invalid_name` | The secret name does not match the allowed ASCII identifier format. |
| `secrets.value_too_large` | The secret value is empty or exceeds the 64 KiB limit. |
| `secrets.limit_exceeded` | The secret count limit for this scope (512) has been reached. |
| `memory.revision_conflict` | The memory entry changed under the caller's expected revision; the current entry is returned. |
| `memory.contains_secret` | The memory entry contains a detected secret and was rejected. |
| `memory.label_taken` | Another valid memory entry in the workspace already uses this label. |
| `memory.too_large` | A memory entry field exceeds its size or count limit. |
| `memory.language` | The memory entry has too much non-English prose under the C-08 language rule. |
| `memory.rate_limited` | The per-session workspace memory write rate limit was exceeded. |
| `memory.limit_reached` | The workspace has reached the maximum number of valid memory entries. |
| `memory.import_invalid` | The workspace memory import Markdown file is malformed or failed validation. |
| `memory.import_stale` | Workspace memory changed between import preview and apply. |
| `workitems.not_found` | The work item does not exist. |
| `workitems.revision_conflict` | The work item or note changed under the caller's expected revision. |
| `workitems.invalid_key` | The work item key or prefix is malformed. |
| `workitems.root_not_in_workspace` | The requested root does not belong to the work item's workspace. |
| `workitems.config_invalid` | The workitems configuration is invalid. |
| `ssh.not_found` | The SSH configuration does not exist in the caller's scope. |
| `ssh.name_taken` | Another SSH configuration in the same scope already uses this name. |
| `ssh.invalid_config` | An SSH configuration value or its ProxyJump is invalid. |
| `ssh.import_invalid` | The `~/.ssh/config` file cannot be imported; the message gives a line number and a reason code. |
| `ssh.host_key_unknown` | The SSH server's host key is in neither `known_hosts` nor the configuration's trusted keys; the message gives its SHA256 fingerprint. |
| `ssh.host_key_changed` | The SSH server's host key differs from the one on file; the message gives the old and the new SHA256 fingerprints. |
| `ssh.host_key_revoked` | The SSH server's host key is revoked in `known_hosts` and cannot be trusted. |
| `ssh.key_file_not_found` | The private key file does not exist; the message gives only its file name. |
| `ssh.key_file_invalid` | The private key file is not a regular file, is too large or cannot be read or parsed. |
| `ssh.passphrase_required` | The private key is protected by a passphrase and none is stored or provided. |
| `ssh.password_required` | The configuration uses a password and none is stored or provided. |
| `ssh.auth_failed` | The SSH server refused the authentication. |
| `ssh.connect_failed` | The SSH connection failed before authentication; the failing step is named in the typed result. |
| `ssh.forward_limit` | The configuration already has the maximum number of open forwards (64). |
| `database.not_found` | The database connection does not exist in the caller's scope. |
| `database.name_taken` | Another database connection in the same scope already uses this name. |
| `database.invalid_connection` | A database connection value is invalid, for example a missing environment label or an SSH configuration of another scope. |
| `database.invalid_url` | The connection URL is not valid; the message never repeats the URL. |
| `database.file_invalid` | A certificate or key file is missing, is not a regular file of at most 1 MiB or cannot be read. |
| `database.password_required` | The connection uses a password and none is stored or provided. |
| `database.auth_failed` | The database server refused the user or the authentication method. |
| `database.db_not_found` | The database server has no database of that name. |
| `database.tls_failed` | The TLS handshake with the database server failed or its certificate was refused. |
| `database.timeout` | The database server did not answer in time. |
| `database.tunnel_failed` | The SSH tunnel to the database could not be opened. |
| `database.unreachable` | The database server could not be reached. |
| `database.query_failed` | A statement failed on the server; the server's cleaned text and SQLSTATE travel in the statement result, never in the error. |
| `database.warning_required` | A write or DDL on a prod-labelled connection needs acknowledged_warning = true while the connection's warning is on. |
| `database.session_not_found` | The query session does not exist, was closed or idled out, or belongs to another workspace. |
| `database.session_busy` | The session is running a statement; one runs at a time. |
| `database.session_limit` | The connection already has 16 open sessions. |
| `database.cursor_expired` | The result cursor or the cell is no longer available: it idled out for 5 minutes, a newer run replaced it, or the cell was not kept. |
| `database.sql_too_large` | The SQL is larger than 1 MiB or holds more than 1000 statements. |
| `database.export_path_invalid` | The export path is not an absolute path to a regular file in a directory, or it resolves to a directory, a device or a symlink pointing outside its directory. |
| `database.export_exists` | The export file exists and overwrite was not confirmed. |
| `database.export_invalid` | An export needs exactly one read statement and, for SQL INSERT, a table name. |
| `database.invalid_filter` | A table filter must be one condition; a second statement is refused. |
| `database.export_too_large` | The export reached the 4 GiB file limit and was removed. |
| `database.export_grant_invalid` | The export grant token is missing, unknown, already used, expired, or belongs to another session or connection. |
| `database.agent_refused` | An agent database tool refused the call before it reached the server: the statement is not one the tool allows, the connection is not visible or its label forbids writes, or the session's SQL rules cannot be trusted. |
| `database.agent_rate_limited` | An agent session made more than 30 `fugue_db_*` calls in a minute. |
| `database.agent_denied` | The user denied the write the agent asked for, or the approval could not be used for it. |
| `lang.consent_required` | The workspace has not allowed language servers to run; nothing was started. |
| `lang.no_server` | No language server is installed for the file's language; the message names the command to install. |
| `lang.timeout` | The language server did not answer within 5 seconds. |
| `lang.server_failed` | The language server failed and its restart budget (3 starts in 5 minutes) is used up. |
| `apiclient.not_found` | The requested API client file or environment does not exist. |
| `apiclient.invalid` | An API client file or field is invalid; the message never includes a secret value. |
| `apiclient.unsupported_protocol` | The request protocol is not supported yet. |
| `apiclient.unsupported_schema` | The file uses a newer schema version than this host supports. |
| `apiclient.contains_secret` | A credential field or environment secret variable contains a literal secret value instead of a variable or secret reference. |
| `apiclient.missing_variable` | A referenced template variable is not defined in the request, enclosing folders, environment or dynamic variables. |
| `apiclient.secret_not_found` | A secret variable references a secret that does not exist in the secret store. |
| `apiclient.vault_locked` | The vault is locked and a secret variable cannot be opened. |
| `apiclient.conflict` | The file changed on disk since the version the operation was based on; nothing was written. |
| `apiclient.duplicate_id` | Two or more request files share the same id. |
| `apiclient.limit_exceeded` | An API client size or count limit was exceeded. |
| `apiclient.alias_bomb` | The YAML document exceeded anchor, alias or expansion limits. |
| `apiclient.unknown_field` | The YAML document contains an unknown field. |
| `apiclient.secret_binding_unapproved` | A secret variable binding has not been approved by the user for this workspace and environment. |
| `apiclient.egress_blocked` | The target address or redirect was blocked by egress policy. |
| `apiclient.dns_failed` | DNS resolution for the target host failed. |
| `apiclient.connect_failed` | Connecting to the target host failed. |
| `apiclient.tls_failed` | The TLS handshake or certificate verification failed. |
| `apiclient.timeout` | The request timed out. |
| `apiclient.canceled` | The exchange was canceled. |
| `apiclient.too_many_redirects` | The request exceeded the maximum redirect limit. |
| `apiclient.decompression_bomb` | The compressed response exceeded the decompression ratio or size limit. |
| `apiclient.save_path_invalid` | The response save path is invalid, a directory, a device, or a symlink pointing outside the chosen directory. |
| `apiclient.save_grant_invalid` | The response save grant token is missing, unknown, expired, already used, or belongs to another connection or workspace. |
| `argocd.not_found` | The ArgoCD profile does not exist in the caller's scope. |
| `argocd.name_taken` | Another ArgoCD profile in the same scope already uses this name. |
| `argocd.invalid_profile` | An ArgoCD profile value is invalid, or the combination is not allowed (for example agent access write on prod or an unknown label). |
| `argocd.mode_unsupported` | The authentication mode is reserved and not available yet. |
| `argocd.auth_required` | The profile has no live session; the typed reason says whether a login, a secret or a new login after repeated failures is needed. |
| `argocd.auth_failed` | The ArgoCD server refused the credentials or the token. |
| `argocd.tls_failed` | The TLS handshake or certificate verification of the ArgoCD server failed; check the CA, or enable tls_insecure for local and API token profiles. |
| `argocd.connect_failed` | The ArgoCD server could not be reached. |
| `argocd.timeout` | The ArgoCD server did not answer within 15 seconds. |
| `argocd.redirect_blocked` | A redirect left the profile's base URL or downgraded https to http and was not followed. |
| `argocd.request_failed` | The ArgoCD server answered with an unexpected status or body. |
| `argocd.client_error` | The ArgoCD server refused the request with a 4xx status; retrying the same request will not help. |
| `argocd.rate_limited` | The ArgoCD server or a proxy in front of it answered 429; retry after a pause. |
| `argocd.server_error` | The ArgoCD server answered with a 5xx status; retrying later may help. |

## Hidden on purpose

| Code | Reason |
| --- | --- |
| `internal` | An unexpected failure; its detail stays in the host's logs and clients see only a generic message. |
