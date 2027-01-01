//! Generates the Host API message types from `proto/fugue/**` with a pure-Rust compiler, so no `protoc`
//! binary is needed. Only the files the client uses are compiled; their imports come along.

use std::collections::BTreeSet;
use std::path::PathBuf;

const PROTOS: &[&str] = &[
    "fugue/appstate/v1/appstate.proto",
    "fugue/accounts/v1/accounts.proto",
    "fugue/host/v1/error_detail.proto",
    "fugue/vendors/v1/composer.proto",
    "fugue/host/v1/host.proto",
    "fugue/interaction/v1/interaction.proto",
    "fugue/secrets/v1/secrets.proto",
    "fugue/vault/v1/vault.proto",
    "fugue/vendors/v1/vendors.proto",
    "fugue/transcript/v1/transcript.proto",
    "fugue/workspace/v1/workspace.proto",
    "fugue/tasks/v1/tasks.proto",
    "fugue/workitems/v1/workitems.proto",
    "fugue/pulls/v1/pulls.proto",
    "fugue/memory/v1/memory.proto",
    "fugue/uiactions/v1/uiactions.proto",
    "fugue/lang/v1/lang.proto",
    "fugue/ssh/v1/ssh.proto",
    "fugue/apiclient/v1/apiclient.proto",
    "fugue/database/v1/database.proto",
    "fugue/argocd/v1/argocd.proto",
    "fugue/tasks/v1/proposal.proto",
    "fugue/database/v1/query.proto",
];

/// Messages that carry a secret, a token, a SQL text, a result cell or the user's own notes and memory. prost 0.14 ignores
/// `debug_redact`, so each of these (and every message that holds one, see `with_containers`) gets no derived `Debug`.
const SENSITIVE: &[&str] = &[
    ".fugue.ssh.v1.SaveRequest",
    ".fugue.ssh.v1.ProvideSecretRequest",
    ".fugue.database.v1.SaveConnectionRequest",
    ".fugue.database.v1.TestConnectionRequest",
    ".fugue.database.v1.ProvidePasswordRequest",
    ".fugue.database.v1.ParseConnectionURLRequest",
    ".fugue.argocd.v1.SaveProfileRequest",
    ".fugue.argocd.v1.ProvideSecretRequest",
    ".fugue.apiclient.v1.ApiAuth",
    ".fugue.apiclient.v1.ApiEnvVariable",
    ".fugue.apiclient.v1.ApiKeyValue",
    ".fugue.apiclient.v1.ApiBody",
    ".fugue.apiclient.v1.ApiMultipartPart",
    ".fugue.apiclient.v1.ApiGraphQLBody",
    ".fugue.apiclient.v1.SendRequest",
    ".fugue.apiclient.v1.ApiWarningRequiredEvent",
    ".fugue.apiclient.v1.RegisterSaveGrantResponse",
    ".fugue.apiclient.v1.ApiReceivedEvent",
    ".fugue.apiclient.v1.ApiHistoryEntry",
    ".fugue.apiclient.v1.ApiVariable",
    ".fugue.apiclient.v1.ParseCurlRequest",
    ".fugue.apiclient.v1.ExportCurlResponse",
    ".fugue.apiclient.v1.ApiStartedEvent",
    ".fugue.memory.v1.WriteEntryRequest",
    ".fugue.memory.v1.MemoryEntry",
    ".fugue.memory.v1.MemoryHistoryEntry",
    ".fugue.memory.v1.ExportMemoryResponse",
    ".fugue.memory.v1.PreviewImportRequest",
    ".fugue.memory.v1.MemoryImportPreviewItem",
    ".fugue.memory.v1.MemorySearchResult",
    ".fugue.memory.v1.SearchEntriesRequest",
    ".fugue.workitems.v1.WorkItemStep",
    ".fugue.workitems.v1.WorkItemStepInput",
    ".fugue.workitems.v1.WorkItemNote",
    ".fugue.workitems.v1.SessionPlanStep",
    ".fugue.workitems.v1.UpdateNoteRequest",
    ".fugue.workitems.v1.CreateLocalWorkItemRequest",
    ".fugue.tasks.v1.ChannelLine",
    ".fugue.tasks.v1.PostChannelMessageRequest",
    ".fugue.lang.v1.SyncDocumentRequest",
    // The user's files, their paths and the destinations written in them (FUG-496).
    ".fugue.workspace.v1.ReadLocalFileRequest",
    ".fugue.workspace.v1.ReadLocalFileResponse",
    ".fugue.workspace.v1.LocalFileLink",
    ".fugue.workspace.v1.LineMarks",
    ".fugue.workspace.v1.LineChange",
    ".fugue.workspace.v1.OpenFile",
    // What an agent asks the app to show: its values, its target and what it tells (FUG-514).
    ".fugue.uiactions.v1.UiEvent",
    ".fugue.uiactions.v1.UiValue",
    ".fugue.uiactions.v1.UiAction",
    ".fugue.uiactions.v1.MuteUISessionRequest",
];

/// Every message of these files is SQL text, a result or an export grant.
const SENSITIVE_FILES: &[&str] = &["fugue/database/v1/query.proto"];

/// `names` plus every message that holds one of them in a field, transitively: a derived `Debug` needs `Debug` on each field.
fn with_containers(fds: &prost_types::FileDescriptorSet) -> BTreeSet<String> {
    fn collect(prefix: &str, message: &prost_types::DescriptorProto, out: &mut Vec<(String, Vec<String>)>) {
        let name = format!("{prefix}.{}", message.name());
        let refs = message.field.iter().filter_map(|f| f.type_name.clone()).collect();
        out.push((name.clone(), refs));
        for nested in &message.nested_type {
            collect(&name, nested, out);
        }
    }
    let mut all = Vec::new();
    let mut set = BTreeSet::new();
    for file in &fds.file {
        let before = all.len();
        for message in &file.message_type {
            collect(&format!(".{}", file.package()), message, &mut all);
        }
        if SENSITIVE_FILES.contains(&file.name()) {
            set.extend(all[before..].iter().map(|(name, _)| name.clone()));
        }
    }
    for name in SENSITIVE_FILES {
        assert!(fds.file.iter().any(|f| f.name() == *name), "SENSITIVE_FILES names a file that was not compiled: {name}");
    }
    set.extend(SENSITIVE.iter().map(|name| (*name).to_owned()));
    for name in SENSITIVE {
        assert!(all.iter().any(|(n, _)| n == name), "SENSITIVE names a message that no proto declares: {name}");
    }
    loop {
        let grown: Vec<String> =
            all.iter().filter(|(n, refs)| !set.contains(n) && refs.iter().any(|r| set.contains(r))).map(|(n, _)| n.clone()).collect();
        if grown.is_empty() {
            return set;
        }
        set.extend(grown);
    }
}

fn main() {
    // Cargo runs a build script in the package directory; the protos live at the repository root.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../proto");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", root.display());
    let fds = protox::compile(PROTOS, [&root]).unwrap_or_else(|err| panic!("compile the Host API protos: {err}"));
    // These messages carry a secret (a login code, a passphrase, a recovery key, a secret value) and have a
    // hand-written `Debug` that hides it.
    let sensitive = with_containers(&fds);
    // `skip_debug` replaces what an earlier call set, so the computed set and the hand-written list go in one call.
    let by_hand = [
        ".fugue.accounts.v1.SubmitLoginCodeRequest",
        ".fugue.vault.v1.SetupRequest",
        ".fugue.vault.v1.SetupResponse",
        ".fugue.vault.v1.UnlockRequest",
        ".fugue.vault.v1.UnlockWithRecoveryRequest",
        ".fugue.secrets.v1.PutSecretRequest",
        // A prompt is the user's own text: it must not reach a log, even by a stray `{:?}`.
        ".fugue.vendors.v1.SendRequest",
        ".fugue.vendors.v1.SteerRequest",
        ".fugue.vendors.v1.QueuePromptRequest",
        // The callback address carries an authorization code, the sign-in address a state.
        ".fugue.vendors.v1.SubmitSessionMcpOAuthCallbackRequest",
        ".fugue.vendors.v1.AuthenticateSessionMcpResponse",
        // A file's name and bytes are the user's own data.
        ".fugue.vendors.v1.Attachment",
        ".fugue.vendors.v1.FileReference",
        ".fugue.vendors.v1.AttachmentCandidate",
        ".fugue.vendors.v1.AttachmentVerdict",
        ".fugue.vendors.v1.CheckAttachmentsRequest",
        ".fugue.vendors.v1.CheckAttachmentsResponse",
        // A pending request holds a command, a summary and the whole input of a tool call; an answer may hold a secret.
        ".fugue.interaction.v1.PendingRequest",
        ".fugue.interaction.v1.ApprovalCard",
        ".fugue.interaction.v1.CardPreview",
        ".fugue.interaction.v1.ListPendingResponse",
        ".fugue.interaction.v1.QuestionAnswer",
        ".fugue.interaction.v1.AnswerRequest",
        // The preferences are the user's own document, which a newer client may extend with anything.
        ".fugue.appstate.v1.GetPreferencesResponse",
        ".fugue.appstate.v1.PutPreferencesRequest",
        // A layout names the sessions the window shows.
        ".fugue.appstate.v1.SavedWindow",
        ".fugue.appstate.v1.ListWindowsResponse",
        ".fugue.appstate.v1.PutWindowRequest",
        // A workspace holds the raw `fugue.toml` and the values of a policy change; configuration is not for a log.
        ".fugue.workspace.v1.Workspace",
        ".fugue.workspace.v1.PolicyDiffEntry",
        ".fugue.workspace.v1.GetWorkspaceResponse",
        ".fugue.workspace.v1.GetEffectiveConfigResponse",
        ".fugue.workspace.v1.ValidateConfigRequest",
        ".fugue.workspace.v1.UpdateWorkspaceConfigRequest",
        ".fugue.workspace.v1.UpdateWorkspaceConfigResponse",
        ".fugue.workspace.v1.ConfirmWorkspaceConfigResponse",
        ".fugue.workspace.v1.RejectWorkspaceConfigResponse",
    ];
    prost_build::Config::new()
        // The bytes of a file are shared with the composer that holds them, not copied into the request.
        .bytes([".fugue.vendors.v1.Attachment.data"])
        .skip_debug(sensitive.iter().map(String::as_str).chain(by_hand))
        .compile_fds(fds)
        .unwrap_or_else(|err| panic!("generate Rust from the Host API protos: {err}"));
}
