//! A stopped session for the demo (FUG-558): `FUGUE_DEMO=1 FUGUE_DEMO_STOPPED=1` answers every demo session's composer as the
//! host does for a detached, resumable one, so the banner can be seen and driven with no host. `FUGUE_DEMO_STOPPED=pending` also
//! presses Resume, which with no host never answers: the pending state stays on screen. The words are the host's own (the
//! fixed texts of `internal/vendor/composer_stopped.go`), copied here because there is no host to ask.

use fugue_hostlink::{Enter, SessionComposer, SessionInfo, StoppedNotice, VendorKind};

use std::sync::OnceLock;

use crate::env::env_flag;

/// What `FUGUE_DEMO_STOPPED` asks for: nothing, the banner at rest, or Resume pressed and waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Demo {
    Off,
    Rest,
    Pending,
}

/// Read once: the environment does not change while the app runs.
pub(crate) fn demo() -> Demo {
    static DEMO: OnceLock<Demo> = OnceLock::new();
    *DEMO.get_or_init(|| {
        if !env_flag("FUGUE_DEMO", false) {
            return Demo::Off;
        }
        match std::env::var("FUGUE_DEMO_STOPPED").as_deref() {
            Ok("pending") => Demo::Pending,
            Ok(_) if env_flag("FUGUE_DEMO_STOPPED", false) => Demo::Rest,
            _ => Demo::Off,
        }
    })
}

/// The host's answer for a detached session that can resume.
pub(crate) fn answer() -> SessionComposer {
    SessionComposer {
        stopped: true,
        send_resumes: true,
        enter: Enter::Send,
        notice: Some(StoppedNotice {
            title: "Session detached".into(),
            reason: "The host restarted while this session ran.".into(),
            next: "Send or Resume continues the same conversation with the vendor's own resume. No earlier turn runs again.".into(),
            needs_banner: true,
            resuming_hint: "Resuming this session…".into(),
        }),
        session: SessionInfo {
            vendor: Some(VendorKind::Claude),
            state: "detached".into(),
            model: "sonnet".into(),
            workspace_id: "demo".into(),
            root_name: "app".into(),
            resumable: true,
            closable: true,
            ..SessionInfo::default()
        },
        ..SessionComposer::default()
    }
}
