//! The account settings of the host configuration, as the vendor session runtime reads them.

use std::sync::Arc;

use fugue_workspace::{Error, Result, Workspaces};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::WorkspaceHost;
use crate::services::vendor::{AccountSettings, Configured, Unread};

/// The extra accounts of the host configuration; only the user's own file can name them.
pub(crate) fn account_settings(model: &Workspaces) -> Result<Configured> {
    let host = model.global_config()?.host;
    Ok(Configured {
        enabled: host.multi_account_enabled && host.multi_account_terms_accepted,
        claude: host.extra_accounts.get("claude").cloned().unwrap_or_default(),
    })
}

impl AccountSettings for WorkspaceHost {
    fn configured(self: Arc<Self>) -> BoxFuture<'static, std::result::Result<Configured, Unread>> {
        async move {
            let model = Arc::clone(&self.model);
            let read = tokio::task::spawn_blocking(move || account_settings(&model));
            match tokio::time::timeout(self.wait, read).await {
                Ok(Ok(configured)) => Ok(configured?),
                Ok(Err(_)) => Err(Error::unreached().into()),
                Err(_) => Err(Unread::Late),
            }
        }
        .boxed()
    }
}
