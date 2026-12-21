package errcode

import (
	"context"
	"errors"
)

// Code is a stable, machine-readable error identifier. Codes are part of the
// Host API contract and never change meaning.
type Code string

// The codes. Each must appear in docs/error-codes.md as public or hidden;
// TestErrorCodesPublished enforces it and TestRegistryCoversEveryCode keeps
// Registry in step.
const (
	Internal           Code = "internal"
	InvalidArgument    Code = "invalid_argument"
	NotFound           Code = "not_found"
	AlreadyExists      Code = "already_exists"
	FailedPrecondition Code = "failed_precondition"
	PermissionDenied   Code = "permission_denied"
	Unavailable        Code = "unavailable"
	Canceled           Code = "canceled"
	DeadlineExceeded   Code = "deadline_exceeded"
	UnsupportedVersion Code = "unsupported_version"
	FrameTooLarge      Code = "frame_too_large"

	InteractionNotFound              Code = "interaction.not_found"
	InteractionAlreadyAnswered       Code = "interaction.already_answered"
	InteractionStaleIncarnation      Code = "interaction.stale_incarnation"
	InteractionOptionNotOffered      Code = "interaction.option_not_offered"
	InteractionTextTooLarge          Code = "interaction.text_too_large"
	WorkspaceNotFound                Code = "workspace.not_found"
	WorkspaceAlreadyExists           Code = "workspace.already_exists"
	WorkspaceConfigInvalid           Code = "workspace.config_invalid"
	WorkspaceConfigChanged           Code = "workspace.config_changed"
	WorkspaceConfigUnconfirmed       Code = "workspace.config_unconfirmed"
	WorkspaceRootInvalid             Code = "workspace.root_invalid"
	WorkspaceRootMissing             Code = "workspace.root_missing"
	WorkspacePathDenied              Code = "workspace.path_denied"
	WorkspaceOwnershipInvalid        Code = "workspace.ownership_invalid"
	WorkspaceConfigTooLarge          Code = "workspace.config_too_large"
	WorkspacePathOutsideRoot         Code = "workspace.path_outside_root"
	WorkspaceFileNotFound            Code = "workspace.file_not_found"
	WorkspaceFileTooLarge            Code = "workspace.file_too_large"
	WorkspaceNotText                 Code = "workspace.not_text"
	WorkspaceFileChanged             Code = "workspace.file_changed"
	WorkspaceFileReadOnly            Code = "workspace.file_read_only"
	WorkspaceFileExists              Code = "workspace.file_exists"
	WorkspaceCreateInvalid           Code = "workspace.create_invalid"
	ImagePathNotAllowed              Code = "image.path_not_allowed"
	ImageNotFound                    Code = "image.not_found"
	ImageTooLarge                    Code = "image.too_large"
	ImageUnsupportedType             Code = "image.unsupported_type"
	VendorUnsupported                Code = "vendor.unsupported"
	VendorSessionNotFound            Code = "vendor.session_not_found"
	VendorSessionState               Code = "vendor.session_state"
	VendorTurnNotActive              Code = "vendor.turn_not_active"
	VendorCapacity                   Code = "vendor.capacity"
	VendorVaultLocked                Code = "vendor.vault_locked"
	VendorInvalidProfile             Code = "vendor.invalid_profile"
	VendorUnknownCommand             Code = "vendor.unknown_command"
	VendorCommandUnavailable         Code = "vendor.command_unavailable"
	VendorCommandConflict            Code = "vendor.command_conflict"
	VendorWorkspaceMismatch          Code = "vendor.workspace_mismatch"
	VendorInvalidMode                Code = "vendor.invalid_mode"
	VendorModeUnsupported            Code = "vendor.mode_unsupported"
	TranscriptSessionNotFound        Code = "transcript.session_not_found"
	TranscriptItemNotFound           Code = "transcript.item_not_found"
	TranscriptItemNotOpenable        Code = "transcript.item_not_openable"
	VaultInvalidPassphrase           Code = "vault.invalid_passphrase"
	VaultRateLimited                 Code = "vault.rate_limited"
	VaultNotConfigured               Code = "vault.not_configured"
	VaultAlreadyConfigured           Code = "vault.already_configured"
	AppStateRevisionConflict         Code = "appstate.revision_conflict"
	AppStateInvalidDocument          Code = "appstate.invalid_document"
	AppStateTooLarge                 Code = "appstate.too_large"
	AppStateTooManyWindows           Code = "appstate.too_many_windows"
	TasksSendRateLimited             Code = "tasks.send_rate_limited"
	TasksTeamNotFound                Code = "tasks.team_not_found"
	TasksTaskNotFound                Code = "tasks.task_not_found"
	TasksTeamEnded                   Code = "tasks.team_ended"
	TasksPostTooLarge                Code = "tasks.post_too_large"
	TasksTaskNotUnknown              Code = "tasks.task_not_unknown"
	TasksTaskNotDone                 Code = "tasks.task_not_done"
	TasksTaskNotRunning              Code = "tasks.task_not_running"
	TasksTaskNotRestartable          Code = "tasks.task_not_restartable"
	TasksRevisionConflict            Code = "tasks.revision_conflict"
	StoreRecordNotFound              Code = "secrets.not_found"
	SecretsInvalidName               Code = "secrets.invalid_name"
	SecretsValueTooLarge             Code = "secrets.value_too_large"
	SecretsLimitExceeded             Code = "secrets.limit_exceeded"
	MemoryRevisionConflict           Code = "memory.revision_conflict"
	MemoryContainsSecret             Code = "memory.contains_secret"
	MemoryLabelTaken                 Code = "memory.label_taken"
	MemoryTooLarge                   Code = "memory.too_large"
	MemoryLanguage                   Code = "memory.language"
	MemoryRateLimited                Code = "memory.rate_limited"
	MemoryLimitReached               Code = "memory.limit_reached"
	MemoryImportInvalid              Code = "memory.import_invalid"
	MemoryImportStale                Code = "memory.import_stale"
	WorkitemsNotFound                Code = "workitems.not_found"
	WorkitemsRevisionConflict        Code = "workitems.revision_conflict"
	WorkitemsInvalidKey              Code = "workitems.invalid_key"
	WorkitemsRootNotInWorkspace      Code = "workitems.root_not_in_workspace"
	WorkitemsConfigInvalid           Code = "workitems.config_invalid"
	LangConsentRequired              Code = "lang.consent_required"
	LangNoServer                     Code = "lang.no_server"
	LangTimeout                      Code = "lang.timeout"
	LangServerFailed                 Code = "lang.server_failed"
	SSHNotFound                      Code = "ssh.not_found"
	SSHNameTaken                     Code = "ssh.name_taken"
	SSHInvalidConfig                 Code = "ssh.invalid_config"
	SSHImportInvalid                 Code = "ssh.import_invalid"
	SSHHostKeyUnknown                Code = "ssh.host_key_unknown"
	SSHHostKeyChanged                Code = "ssh.host_key_changed"
	SSHHostKeyRevoked                Code = "ssh.host_key_revoked"
	SSHKeyFileNotFound               Code = "ssh.key_file_not_found"
	SSHKeyFileInvalid                Code = "ssh.key_file_invalid"
	SSHKeyUnlockRequired             Code = "ssh.passphrase_required"
	SSHPasswordRequired              Code = "ssh.password_required"
	SSHAuthFailed                    Code = "ssh.auth_failed"
	SSHConnectFailed                 Code = "ssh.connect_failed"
	SSHForwardLimit                  Code = "ssh.forward_limit"
	DatabaseNotFound                 Code = "database.not_found"
	DatabaseNameTaken                Code = "database.name_taken"
	DatabaseInvalidConnection        Code = "database.invalid_connection"
	DatabaseInvalidURL               Code = "database.invalid_url"
	DatabaseFileInvalid              Code = "database.file_invalid"
	DatabasePasswordRequired         Code = "database.password_required"
	DatabaseAuthFailed               Code = "database.auth_failed"
	DatabaseDBNotFound               Code = "database.db_not_found"
	DatabaseTLSFailed                Code = "database.tls_failed"
	DatabaseTimeout                  Code = "database.timeout"
	DatabaseTunnelFailed             Code = "database.tunnel_failed"
	DatabaseUnreachable              Code = "database.unreachable"
	DatabaseQueryFailed              Code = "database.query_failed"
	DatabaseWarningRequired          Code = "database.warning_required"
	DatabaseSessionNotFound          Code = "database.session_not_found"
	DatabaseSessionBusy              Code = "database.session_busy"
	DatabaseSessionLimit             Code = "database.session_limit"
	DatabaseCursorExpired            Code = "database.cursor_expired"
	DatabaseSQLTooLarge              Code = "database.sql_too_large"
	DatabaseExportPathInvalid        Code = "database.export_path_invalid"
	DatabaseExportExists             Code = "database.export_exists"
	DatabaseExportInvalid            Code = "database.export_invalid"
	DatabaseInvalidFilter            Code = "database.invalid_filter"
	DatabaseExportTooLarge           Code = "database.export_too_large"
	DatabaseExportGrantInvalid       Code = "database.export_grant_invalid"
	DatabaseAgentRefused             Code = "database.agent_refused"
	DatabaseAgentRateLimited         Code = "database.agent_rate_limited"
	DatabaseAgentDenied              Code = "database.agent_denied"
	APIClientNotFound                Code = "apiclient.not_found"
	APIClientInvalid                 Code = "apiclient.invalid"
	APIClientUnsupportedProtocol     Code = "apiclient.unsupported_protocol"
	APIClientUnsupportedSchema       Code = "apiclient.unsupported_schema"
	APIClientContainsSecret          Code = "apiclient.contains_secret"
	APIClientMissingVariable         Code = "apiclient.missing_variable"
	APIClientSecretNotFound          Code = "apiclient.secret_not_found"
	APIClientVaultLocked             Code = "apiclient.vault_locked"
	APIClientConflict                Code = "apiclient.conflict"
	APIClientDuplicateID             Code = "apiclient.duplicate_id"
	APIClientLimitExceeded           Code = "apiclient.limit_exceeded"
	APIClientAliasBomb               Code = "apiclient.alias_bomb"
	APIClientUnknownField            Code = "apiclient.unknown_field"
	APIClientSecretBindingUnapproved Code = "apiclient.secret_binding_unapproved"
	APIClientEgressBlocked           Code = "apiclient.egress_blocked"
	APIClientDNSFailed               Code = "apiclient.dns_failed"
	APIClientConnectFailed           Code = "apiclient.connect_failed"
	APIClientTLSFailed               Code = "apiclient.tls_failed"
	APIClientTimeout                 Code = "apiclient.timeout"
	APIClientCanceled                Code = "apiclient.canceled"
	APIClientTooManyRedirects        Code = "apiclient.too_many_redirects"
	APIClientDecompressionBomb       Code = "apiclient.decompression_bomb"
	APIClientSavePathInvalid         Code = "apiclient.save_path_invalid"
	APIClientSaveGrantInvalid        Code = "apiclient.save_grant_invalid"
	ArgoCDNotFound                   Code = "argocd.not_found"
	ArgoCDNameTaken                  Code = "argocd.name_taken"
	ArgoCDInvalidProfile             Code = "argocd.invalid_profile"
	ArgoCDModeUnsupported            Code = "argocd.mode_unsupported"
	ArgoCDAuthRequired               Code = "argocd.auth_required"
	ArgoCDAuthFailed                 Code = "argocd.auth_failed"
	ArgoCDTLSFailed                  Code = "argocd.tls_failed"
	ArgoCDConnectFailed              Code = "argocd.connect_failed"
	ArgoCDTimeout                    Code = "argocd.timeout"
	ArgoCDRedirectBlocked            Code = "argocd.redirect_blocked"
	ArgoCDRequestFailed              Code = "argocd.request_failed"
	ArgoCDClientError                Code = "argocd.client_error"
	ArgoCDRateLimited                Code = "argocd.rate_limited"
	ArgoCDServerError                Code = "argocd.server_error"
)

// Entry classifies one code. Hidden codes are never shown to a client; the
// reason says why.
type Entry struct {
	Code   Code
	Public bool
	Note   string
}

// Registry lists every code with its classification.
func Registry() []Entry {
	out := make([]Entry, 0, 64)
	out = append(out, coreAndInteractionRegistry()...)
	out = append(out, workspaceAndVendorRegistry()...)
	out = append(out, serviceRegistry()...)
	out = append(out, proposalRegistry()...)
	out = append(out, remoteImageRegistry()...)
	out = append(out, databaseRegistry()...)
	out = append(out, apiclientRegistry()...)
	out = append(out, argocdRegistry()...)
	return out
}

func coreAndInteractionRegistry() []Entry {
	return []Entry{
		{Internal, false, "an unexpected failure; its detail stays in the host's logs"},
		{InvalidArgument, true, "the request is malformed or a value is out of range"},
		{NotFound, true, "the named thing does not exist"},
		{AlreadyExists, true, "the thing to create already exists"},
		{FailedPrecondition, true, "the system is not in a state that allows the operation"},
		{PermissionDenied, true, "the caller is not allowed to do this"},
		{Unavailable, true, "a dependency is temporarily out of reach; retrying may help"},
		{Canceled, true, "the operation was canceled by its caller"},
		{DeadlineExceeded, true, "the operation took longer than its deadline"},
		{UnsupportedVersion, true, "the client and the host share no Host API version; the typed detail names the host's supported versions"},
		{FrameTooLarge, true, "a stream frame exceeded the size limit"},
		{InteractionNotFound, true, "the interaction request does not exist or is no longer available"},
		{InteractionAlreadyAnswered, true, "the interaction request has already been answered"},
		{InteractionStaleIncarnation, true, "the interaction request belongs to a previous host incarnation"},
		{InteractionOptionNotOffered, true, "the selected outcome or option was not offered"},
		{InteractionTextTooLarge, true, "the interaction answer text or deny note exceeds the size limit"},
	}
}

func workspaceAndVendorRegistry() []Entry {
	return []Entry{
		{WorkspaceNotFound, true, "the workspace does not exist"},
		{WorkspaceAlreadyExists, true, "the workspace already exists"},
		{WorkspaceConfigInvalid, true, "the workspace configuration is invalid"},
		{WorkspaceConfigChanged, true, "the workspace configuration changed since it was reviewed"},
		{WorkspaceConfigUnconfirmed, true, "the workspace configuration requires confirmation"},
		{WorkspaceRootInvalid, true, "the workspace root is invalid"},
		{WorkspaceRootMissing, true, "the workspace root is missing"},
		{WorkspacePathDenied, true, "the workspace path is not allowed"},
		{WorkspaceOwnershipInvalid, true, "workspace ownership or permissions are invalid"},
		{WorkspaceConfigTooLarge, true, "the workspace configuration exceeds the size limit"},
		{WorkspacePathOutsideRoot, true, "the requested path resolves outside the workspace's registered root"},
		{WorkspaceFileNotFound, true, "the requested file does not exist inside the workspace root"},
		{WorkspaceFileTooLarge, true, "the requested file exceeds the 1 MiB read limit"},
		{WorkspaceNotText, true, "the requested file is not UTF-8 text"},
		{WorkspaceFileChanged, true, "the file changed on disk since the version the save was based on; nothing was written"},
		{WorkspaceFileReadOnly, true, "the file is in a read-only root or a protected path and cannot be written"},
		{WorkspaceCreateInvalid, true, "a new query file must be an empty .sql file with a plain name, outside hidden folders and node_modules"},
		{WorkspaceFileExists, true, "something already exists at the path, so the file was not created"},
		{ImagePathNotAllowed, true, "the image path is outside the workspace roots and the user's temp files"},
		{ImageNotFound, true, "the image file does not exist"},
		{ImageTooLarge, true, "the image file or its dimensions exceed the limit"},
		{ImageUnsupportedType, true, "the file is not a PNG, JPEG, GIF or WebP image"},
		{VendorUnsupported, true, "the vendor or operation is not supported in this phase"},
		{VendorSessionNotFound, true, "the vendor session does not exist or is not live"},
		{VendorSessionState, true, "the vendor session state does not allow the operation (busy, closed or not resumable)"},
		{VendorTurnNotActive, true, "no vendor turn is running"},
		{VendorCapacity, true, "the host already runs the maximum number of vendor sessions"},
		{VendorVaultLocked, true, "the vault is locked; vendor sessions cannot start or take input"},
		{VendorInvalidProfile, true, "a session profile value is not allowed"},
		{VendorUnknownCommand, true, "the /fugue: command is not available; it never reaches the vendor"},
		{VendorCommandUnavailable, true, "the registered /fugue: command is not available yet; it never reaches the vendor"},
		{VendorCommandConflict, true, "the command_id was already used for a different command"},
		{VendorWorkspaceMismatch, true, "the session is bound to the workspace root it was created in"},
		{VendorInvalidMode, true, "the permission mode is not allowed for this vendor"},
		{VendorModeUnsupported, true, "the vendor cannot change the permission mode of a running session"},
	}
}

func databaseRegistry() []Entry {
	return []Entry{
		{DatabaseNotFound, true, "the database connection does not exist in the caller's scope"},
		{DatabaseNameTaken, true, "another database connection in the same scope already uses this name"},
		{DatabaseInvalidConnection, true, "a database connection value is invalid, for example a missing environment label or an SSH configuration of another scope"},
		{DatabaseInvalidURL, true, "the connection URL is not valid; the message never repeats the URL"},
		{DatabaseFileInvalid, true, "a certificate or key file is missing, is not a regular file of at most 1 MiB or cannot be read"},
		{DatabasePasswordRequired, true, "the connection uses a password and none is stored or provided"},
		{DatabaseAuthFailed, true, "the database server refused the user or the authentication method"},
		{DatabaseDBNotFound, true, "the database server has no database of that name"},
		{DatabaseTLSFailed, true, "the TLS handshake with the database server failed or its certificate was refused"},
		{DatabaseTimeout, true, "the database server did not answer in time"},
		{DatabaseTunnelFailed, true, "the SSH tunnel to the database could not be opened"},
		{DatabaseUnreachable, true, "the database server could not be reached"},
		{DatabaseQueryFailed, true, "a statement failed on the server; the server's cleaned text and SQLSTATE travel in the statement result, never in the error"},
		{DatabaseWarningRequired, true, "a write or DDL on a prod-labelled connection needs acknowledged_warning = true while the connection's warning is on"},
		{DatabaseSessionNotFound, true, "the query session does not exist, was closed or idled out, or belongs to another workspace"},
		{DatabaseSessionBusy, true, "the session is running a statement; one runs at a time"},
		{DatabaseSessionLimit, true, "the connection already has 16 open sessions"},
		{DatabaseCursorExpired, true, "the result cursor or the cell is no longer available: it idled out for 5 minutes, a newer run replaced it, or the cell was not kept"},
		{DatabaseSQLTooLarge, true, "the SQL is larger than 1 MiB or holds more than 1000 statements"},
		{DatabaseExportPathInvalid, true, "the export path is not an absolute path to a regular file in a directory, or it resolves to a directory, a device or a symlink pointing outside its directory"},
		{DatabaseExportExists, true, "the export file exists and overwrite was not confirmed"},
		{DatabaseExportInvalid, true, "an export needs exactly one read statement and, for SQL INSERT, a table name"},
		{DatabaseInvalidFilter, true, "a table filter must be one condition; a second statement is refused"},
		{DatabaseExportTooLarge, true, "the export reached the 4 GiB file limit and was removed"},
		{DatabaseExportGrantInvalid, true, "the export grant token is missing, unknown, already used, expired, or belongs to another session or connection"},
		{DatabaseAgentRefused, true, "an agent database tool refused the call before it reached the server: the statement is not one the tool allows, the connection is not visible or its label forbids writes, or the session's SQL rules cannot be trusted"},
		{DatabaseAgentRateLimited, true, "an agent session made more than 30 fugue_db_* calls in a minute"},
		{DatabaseAgentDenied, true, "the user denied the write the agent asked for, or the approval could not be used for it"},
	}
}

func apiclientRegistry() []Entry {
	return []Entry{
		{APIClientNotFound, true, "the requested API client file or environment does not exist"},
		{APIClientInvalid, true, "an API client file or field is invalid; the message never includes a secret value"},
		{APIClientUnsupportedProtocol, true, "the request protocol is not supported yet"},
		{APIClientUnsupportedSchema, true, "the file uses a newer schema version than this host supports"},
		{APIClientContainsSecret, true, "a credential field or environment secret variable contains a literal secret value instead of a variable or secret reference"},
		{APIClientMissingVariable, true, "a referenced template variable is not defined in the request, enclosing folders, environment or dynamic variables"},
		{APIClientSecretNotFound, true, "a secret variable references a secret that does not exist in the secret store"},
		{APIClientVaultLocked, true, "the vault is locked and a secret variable cannot be opened"},
		{APIClientConflict, true, "the file changed on disk since the version the operation was based on; nothing was written"},
		{APIClientDuplicateID, true, "two or more request files share the same id"},
		{APIClientLimitExceeded, true, "an API client size or count limit was exceeded"},
		{APIClientAliasBomb, true, "the YAML document exceeded anchor, alias or expansion limits"},
		{APIClientUnknownField, true, "the YAML document contains an unknown field"},
		{APIClientSecretBindingUnapproved, true, "a secret variable binding has not been approved by the user for this workspace and environment"},
		{APIClientEgressBlocked, true, "the target address or redirect was blocked by egress policy"},
		{APIClientDNSFailed, true, "DNS resolution for the target host failed"},
		{APIClientConnectFailed, true, "connecting to the target host failed"},
		{APIClientTLSFailed, true, "the TLS handshake or certificate verification failed"},
		{APIClientTimeout, true, "the request timed out"},
		{APIClientCanceled, true, "the exchange was canceled"},
		{APIClientTooManyRedirects, true, "the request exceeded the maximum redirect limit"},
		{APIClientDecompressionBomb, true, "the compressed response exceeded the decompression ratio or size limit"},
		{APIClientSavePathInvalid, true, "the response save path is invalid, a directory, a device, or a symlink pointing outside the chosen directory"},
		{APIClientSaveGrantInvalid, true, "the response save grant token is missing, unknown, expired, already used, or belongs to another connection or workspace"},
	}
}

func argocdRegistry() []Entry {
	return []Entry{
		{ArgoCDNotFound, true, "the ArgoCD profile does not exist in the caller's scope"},
		{ArgoCDNameTaken, true, "another ArgoCD profile in the same scope already uses this name"},
		{ArgoCDInvalidProfile, true, "an ArgoCD profile value is invalid, or the combination is not allowed (for example agent access write on prod or an unknown label)"},
		{ArgoCDModeUnsupported, true, "the authentication mode is reserved and not available yet"},
		{ArgoCDAuthRequired, true, "the profile has no live session; the typed reason says whether a login, a secret or a new login after repeated failures is needed"},
		{ArgoCDAuthFailed, true, "the ArgoCD server refused the credentials or the token"},
		{ArgoCDTLSFailed, true, "the TLS handshake or certificate verification of the ArgoCD server failed; check the CA, or enable tls_insecure for local and API token profiles"},
		{ArgoCDConnectFailed, true, "the ArgoCD server could not be reached"},
		{ArgoCDTimeout, true, "the ArgoCD server did not answer within 15 seconds"},
		{ArgoCDRedirectBlocked, true, "a redirect left the profile's base URL or downgraded https to http and was not followed"},
		{ArgoCDRequestFailed, true, "the ArgoCD server answered with an unexpected status or body"},
		{ArgoCDClientError, true, "the ArgoCD server refused the request with a 4xx status; retrying the same request will not help"},
		{ArgoCDRateLimited, true, "the ArgoCD server or a proxy in front of it answered 429; retry after a pause"},
		{ArgoCDServerError, true, "the ArgoCD server answered with a 5xx status; retrying later may help"},
	}
}

func serviceRegistry() []Entry {
	return []Entry{
		{TranscriptSessionNotFound, true, "the transcript session does not exist"},
		{TranscriptItemNotFound, true, "the transcript item does not exist in this session"},
		{TranscriptItemNotOpenable, true, "the transcript item has no detail to open: its row does not open"},
		{VaultInvalidPassphrase, true, "the vault passphrase or recovery key is invalid"},
		{VaultRateLimited, true, "too many failed vault unlock attempts; wait before retrying"},
		{VaultNotConfigured, true, "the vault is not configured yet"},
		{VaultAlreadyConfigured, true, "the vault is already configured"},
		{AppStateRevisionConflict, true, "the app-state document changed under the caller's expected revision; the typed detail names the current one"},
		{AppStateInvalidDocument, true, "the layout or preferences document is not valid JSON with an integer schema_version >= 1"},
		{AppStateTooLarge, true, "the layout or preferences document exceeds its size limit"},
		{AppStateTooManyWindows, true, "at most 16 windows can be saved"},
		{TasksSendRateLimited, true, "the sibling send limit is reached (6 per agent and 30 per team per 10 minutes)"},
		{TasksTeamNotFound, true, "the team does not exist"},
		{TasksTaskNotFound, true, "the team task does not exist in this team"},
		{TasksTeamEnded, true, "the team has ended; its channel is read-only"},
		{TasksPostTooLarge, true, "the channel post exceeds the 4 KiB limit"},
		{TasksTaskNotUnknown, true, "the team task is not in the unknown state and cannot be recovered"},
		{TasksTaskNotDone, true, "the team task is not done and cannot be followed up"},
		{TasksTaskNotRunning, true, "the team task is not active and cannot be stopped"},
		{TasksTaskNotRestartable, true, "the team task is not stopped or failed and cannot be restarted"},
		{TasksRevisionConflict, true, "the team changed under the caller's expected revision; the typed detail names the current one"},
		{StoreRecordNotFound, true, "the requested secret does not exist"},
		{SecretsInvalidName, true, "the secret name does not match the allowed ASCII identifier format"},
		{SecretsValueTooLarge, true, "the secret value exceeds the 64 KiB limit or is empty"},
		{SecretsLimitExceeded, true, "the secret count limit for this scope (512) has been reached"},
		{MemoryRevisionConflict, true, "the memory entry changed under the caller's expected revision; the current entry is returned"},
		{MemoryContainsSecret, true, "the memory entry contains a detected secret and was rejected"},
		{MemoryLabelTaken, true, "another valid memory entry in the workspace already uses this label"},
		{MemoryTooLarge, true, "a memory entry field exceeds its size or count limit"},
		{MemoryLanguage, true, "the memory entry has too much non-English prose under the C-08 language rule"},
		{MemoryRateLimited, true, "the per-session workspace memory write rate limit was exceeded"},
		{MemoryLimitReached, true, "the workspace has reached the maximum number of valid memory entries"},
		{MemoryImportInvalid, true, "the workspace memory import Markdown file is malformed or failed validation"},
		{MemoryImportStale, true, "workspace memory changed between import preview and apply"},
		{WorkitemsNotFound, true, "the work item does not exist"},
		{WorkitemsRevisionConflict, true, "the work item or note changed under the caller's expected revision"},
		{WorkitemsInvalidKey, true, "the work item key or prefix is malformed"},
		{WorkitemsRootNotInWorkspace, true, "the requested root does not belong to the work item's workspace"},
		{WorkitemsConfigInvalid, true, "the workitems configuration is invalid"},
		{SSHNotFound, true, "the SSH configuration does not exist in the caller's scope"},
		{SSHNameTaken, true, "another SSH configuration in the same scope already uses this name"},
		{SSHInvalidConfig, true, "an SSH configuration value or its ProxyJump is invalid"},
		{SSHImportInvalid, true, "the ~/.ssh/config file cannot be imported; the message gives a line number and a reason code"},
		{SSHHostKeyUnknown, true, "the SSH server's host key is in neither known_hosts nor the configuration's trusted keys; the message gives its SHA256 fingerprint"},
		{SSHHostKeyChanged, true, "the SSH server's host key differs from the one on file; the message gives the old and the new SHA256 fingerprints"},
		{SSHHostKeyRevoked, true, "the SSH server's host key is revoked in known_hosts and cannot be trusted"},
		{SSHKeyFileNotFound, true, "the private key file does not exist; the message gives only its file name"},
		{SSHKeyFileInvalid, true, "the private key file is not a regular file, is too large or cannot be read or parsed"},
		{SSHKeyUnlockRequired, true, "the private key is protected by a passphrase and none is stored or provided"},
		{SSHPasswordRequired, true, "the configuration uses a password and none is stored or provided"},
		{SSHAuthFailed, true, "the SSH server refused the authentication"},
		{SSHConnectFailed, true, "the SSH connection failed before authentication; the failing step is named in the typed result"},
		{SSHForwardLimit, true, "the configuration already has the maximum number of open forwards (64)"},
		{LangConsentRequired, true, "the workspace has not allowed language servers to run"},
		{LangNoServer, true, "no language server is installed for the file's language"},
		{LangTimeout, true, "the language server did not answer within 5 seconds"},
		{LangServerFailed, true, "the language server failed and its restart budget is used up"},
	}
}

// IsPublic reports whether clients may see the code.
func (c Code) IsPublic() bool {
	for _, e := range Registry() {
		if e.Code == c {
			return e.Public
		}
	}
	return false
}

// Error is an error with a stable Code. Message is for people and must never
// contain a secret or protected payload.
type Error struct {
	code    Code
	message string
	cause   error
	user    bool // the message is a fixed sentence written for the user (NewUser)
}

// New returns an Error with no underlying cause.
func New(code Code, message string) *Error {
	return &Error{code: code, message: message, cause: nil}
}

// Wrap returns an Error that wraps cause; errors.Is and errors.As see through it.
func Wrap(code Code, message string, cause error) *Error {
	return &Error{code: code, message: message, cause: cause}
}

// Code returns the error's code.
func (e *Error) Code() Code { return e.code }

// Message returns the human-readable message without the cause.
func (e *Error) Message() string { return e.message }

// Error implements error. The cause is included for logs; use Expose for
// anything a client sees.
func (e *Error) Error() string {
	if e.cause == nil {
		return string(e.code) + ": " + e.message
	}
	return string(e.code) + ": " + e.message + ": " + e.cause.Error()
}

// Unwrap returns the cause.
func (e *Error) Unwrap() error { return e.cause }

// CodeOf returns the code of the first Error in err's chain. Context
// cancellation and deadline errors map to their codes; anything else is Internal.
func CodeOf(err error) Code {
	var coded *Error
	switch {
	case err == nil:
		return ""
	case errors.As(err, &coded):
		return coded.code
	case errors.Is(err, context.Canceled):
		return Canceled
	case errors.Is(err, context.DeadlineExceeded):
		return DeadlineExceeded
	default:
		return Internal
	}
}

// genericMessage is all a client learns of a hidden or uncoded failure.
const genericMessage = "internal error"

// Expose returns the code and message a client may see for err. A public code
// keeps its message; everything else, including uncoded errors, becomes Internal
// with a generic message so no cause or detail leaks.
func Expose(err error) (Code, string) {
	var coded *Error
	code := CodeOf(err)
	if code.IsPublic() && errors.As(err, &coded) {
		return code, coded.message
	}
	if code.IsPublic() {
		return code, string(code)
	}
	return Internal, genericMessage
}
