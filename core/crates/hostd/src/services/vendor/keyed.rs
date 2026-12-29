//! The end of an extra account's session that runs on a key: the account's own sign-in is not what
//! it is billed to or allowed by.

use fugue_transcript::{Content, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::{CloseReason, FailureClass, TurnEnd};

use super::actor::{Actor, Fault};
use crate::config::LogLevel;

const KEY_NOTICE: &str = "vendor_account_key";
const KEY_TEXT: &str = "The vendor says this session of an extra account runs on an API key or a key helper, not on the account's \
     own sign-in, so the session was ended. Keep keys and key helpers out of the vendor settings of this project and of the \
     shared settings.";

impl Actor {
    /// Ends the session of an extra account that says it runs on a key: it is not on that
    /// account. The CLI says so only with a turn, so the message of that turn has gone out.
    pub(super) async fn refuse_key(&mut self) -> Result<(), Fault> {
        self.log(LogLevel::Warn, "a vendor session of an extra account runs on a key and is ended");
        // Before anything that may wait, as the end of the turn does for its snapshot.
        self.live.revoke_token();
        self.host.accounts.observe_failure(&self.info.vendor, &self.info.account_id, FailureClass::Auth);
        let metadata = NoticeMetadata {
            level: "error".to_owned(),
            code: KEY_NOTICE.to_owned(),
            findings: 0,
            files: 0,
            scan_incomplete: false,
            run: String::new(),
        };
        let content = NoticeContent {
            text: KEY_TEXT.to_owned(),
            hook: String::new(),
            event: String::new(),
            outcome: String::new(),
            exit_code: None,
            link: String::new(),
            sender: String::new(),
        };
        self.notice(Metadata::Notice(metadata), Content::Notice(content)).await?;
        if let Some(turn) = self.fugue_turn() {
            let end = TurnEnd { turn_id: turn, outcome: "failed".to_owned(), failure: FailureClass::Auth, ..TurnEnd::default() };
            self.persist_turn_end(end).await?;
        }
        let proof = self.live.session.close(CloseReason::ActorFailure).await;
        self.closed(CloseReason::ActorFailure, proof).await
    }
}
