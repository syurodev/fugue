//! Generates the Host API message types from `proto/fugue/**` with a pure-Rust compiler, so no `protoc`
//! binary is needed. Only the files the client uses are compiled; their imports come along.

use std::path::PathBuf;

const PROTOS: [&str; 22] = [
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

fn main() {
    // Cargo runs a build script in the package directory; the protos live at the repository root.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../proto");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", root.display());
    let fds = protox::compile(PROTOS, [&root]).unwrap_or_else(|err| panic!("compile the Host API protos: {err}"));
    // These messages carry a secret (a login code, a passphrase, a recovery key, a secret value) and have a
    // hand-written `Debug` that hides it.
    prost_build::Config::new()
        .skip_debug([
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
        ])
        .compile_fds(fds)
        .unwrap_or_else(|err| panic!("generate Rust from the Host API protos: {err}"));
}
