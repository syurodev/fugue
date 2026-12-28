//! The wait before the first read of a session is made again.

use gpui::Context;

use crate::rows_model::Pause;
use crate::transcript::Transcript;

impl Transcript {
    /// The link came back: a pause under way ends and a transcript not yet read is read now.
    pub(crate) fn reconnected_rows(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        live.pause = None;
        let reads = live.rows.reconnected();
        live.send(reads);
        cx.notify();
    }

    pub(super) fn wait(&mut self, pause: Pause, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        live.pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause.after).await;
            let _ = this.update(cx, |this, _| {
                let Some(live) = this.live.as_mut() else { return };
                let reads = live.rows.retry_due(pause.tag);
                live.send(reads);
            });
        }));
    }
}
