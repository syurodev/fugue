//! The generated messages that carry a secret, a token, SQL or the user's own notes derive no `Debug` (prost 0.14 ignores `debug_redact`).

use super::*;
use std::fmt::Debug;
use std::marker::PhantomData;

/// `Probe::<T>::HAS_DEBUG` is true when `T: Debug`: the inherent constant wins when the bound holds, the trait constant is the fallback.
struct Probe<T>(PhantomData<T>);
trait Fallback {
    const HAS_DEBUG: bool = false;
}
impl<T> Fallback for Probe<T> {}
impl<T: Debug> Probe<T> {
    const HAS_DEBUG: bool = true;
}
/// A compile-time check: the build fails when the type has (or, for `has_debug!`, lacks) `Debug`.
macro_rules! no_debug {
    ($ty:ty) => {
        const { assert!(!Probe::<$ty>::HAS_DEBUG, "derives Debug") }
    };
}
macro_rules! has_debug {
    ($ty:ty) => {
        const { assert!(Probe::<$ty>::HAS_DEBUG, "has no Debug") }
    };
}

#[test]
fn a_message_that_carries_a_secret_or_content_has_no_debug() {
    no_debug!(ssh::SaveRequest);
    no_debug!(ssh::ProvideSecretRequest);
    no_debug!(database::SaveConnectionRequest);
    no_debug!(database::TestConnectionRequest);
    no_debug!(database::ProvidePasswordRequest);
    no_debug!(database::ParseConnectionUrlRequest);
    no_debug!(database::RunQueryRequest);
    no_debug!(database::DbValue);
    no_debug!(argocd::SaveProfileRequest);
    no_debug!(argocd::ProvideSecretRequest);
    no_debug!(apiclient::ApiAuth);
    no_debug!(apiclient::ApiKeyValue);
    no_debug!(apiclient::ApiEnvVariable);
    no_debug!(memory::WriteEntryRequest);
    no_debug!(memory::MemoryEntry);
    no_debug!(memory::ExportMemoryResponse);
    no_debug!(memory::PreviewImportRequest);
    no_debug!(workitems::WorkItemNote);
    no_debug!(workitems::WorkItemStep);
    no_debug!(lang::SyncDocumentRequest);
    no_debug!(apiclient::ParseCurlRequest);
    no_debug!(apiclient::ExportCurlResponse);
    no_debug!(apiclient::ApiVariable);
    no_debug!(apiclient::ApiStartedEvent);
    no_debug!(workitems::UpdateNoteRequest);
    no_debug!(workitems::CreateLocalWorkItemRequest);
    no_debug!(memory::MemorySearchResult);
    no_debug!(memory::SearchEntriesRequest);
    no_debug!(tasks::ChannelLine);
    no_debug!(tasks::PostChannelMessageRequest);
    no_debug!(workspace::ReadLocalFileRequest);
    no_debug!(workspace::ReadLocalFileResponse);
    no_debug!(workspace::LocalFileLink);
    no_debug!(workspace::OpenFile);
    no_debug!(uiactions::UiEvent);
    no_debug!(uiactions::UiValue);
    no_debug!(uiactions::UiEntry);
    no_debug!(uiactions::UiAction);
    no_debug!(uiactions::WatchResponse);
    no_debug!(uiactions::GetRequestResponse);
    no_debug!(uiactions::MuteUiSessionRequest);
}

#[test]
fn a_container_of_such_a_message_has_no_debug_either_and_a_plain_message_keeps_it() {
    no_debug!(memory::ListEntriesResponse);
    no_debug!(workitems::GetWorkItemResponse);
    no_debug!(apiclient::SendRequest);
    // The probe itself works: these hold no secret and keep their derived `Debug`.
    has_debug!(ssh::ProvideSecretResponse);
    has_debug!(lang::ListLanguageServersRequest);
    has_debug!(uiactions::GetRequestRequest);
}

#[test]
fn the_older_redactions_still_hide_their_secret() {
    const SECRET: &str = "s3cr3t-value";
    let shown = [
        format!("{:?}", vault::SetupRequest { passphrase: SECRET.into() }),
        format!("{:?}", secrets::PutSecretRequest { value: SECRET.into(), ..Default::default() }),
        format!("{:?}", interaction::AnswerRequest { text: Some(SECRET.into()), ..Default::default() }),
        format!("{:?}", accounts::SubmitLoginCodeRequest { code: SECRET.into(), ..Default::default() }),
    ];
    for text in shown {
        assert!(!text.contains(SECRET), "{text}");
    }
}
