//! What the tests of `agent_screens.rs` stand on: a made-up screen and a window with it on the real frame.

use std::collections::BTreeMap;
use std::time::Instant;

use fugue_store::{AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentStore, AgentValue, SessionStore, SlotId};
use gpui::prelude::*;
use gpui::{TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::*;
use crate::frame::FrameInit;
use crate::{grid_keys, sample_data};

/// The made-up screen. It stands in the Accounts slot, which this version draws.
#[derive(Default)]
pub(super) struct Editor {
    pub(super) shown: Vec<AgentRequest>,
    pub(super) unsaved: bool,
    pub(super) locked: usize,
}

impl AgentScreen for Editor {
    const ID: &'static str = "example.editor";
    const SLOT: SlotKind = SlotKind::Accounts;

    fn show(&mut self, request: AgentRequest, _: &mut Window, _: &mut Context<Self>) {
        self.shown.push(request);
    }

    fn holds_unsaved(&self, _: &App) -> bool {
        self.unsaved
    }

    fn lock(&mut self, _: &mut Context<Self>) {
        self.locked += 1;
        self.shown.clear();
    }
}

pub(super) struct Rig<'a> {
    pub(super) frame: Entity<AppFrame>,
    pub(super) editor: Entity<Editor>,
    pub(super) requests: Entity<AgentStore>,
    pub(super) store: Entity<SessionStore>,
    pub(super) cx: &'a mut VisualTestContext,
}

pub(super) fn open_window<'a>(store: &Entity<SessionStore>, id: &'static str, cx: &'a mut TestAppContext) -> Rig<'a> {
    let editor = cx.new(|_| Editor::default());
    let (mut frame, held) = (None, store.clone());
    let (_, cx) = cx.add_window_view(|window, cx| {
        let init = FrameInit { launched: Instant::now(), store: held, starter: None, window_id: id, demo: true };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    cx.run_until_parked();
    let frame = frame.unwrap();
    let registered = screen(&editor);
    let requests = frame.update(cx, |frame, cx| {
        frame.agent.screens = vec![registered];
        let requests = frame.window_state.read(cx).agent().clone();
        requests.update(cx, |requests, cx| requests.on_test_clock(1_000, cx));
        frame.sync_agent(cx);
        requests
    });
    cx.run_until_parked();
    Rig { frame, editor, requests, store: store.clone(), cx }
}

pub(super) fn demo(cx: &mut TestAppContext) -> Entity<SessionStore> {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    cx.new(|cx| SessionStore::demo(sample_data::workspaces(), sample_data::ACTIVE_SESSION_ID, cx))
}

pub(super) fn request(id: &str, workspace: &str) -> AgentRequest {
    AgentRequest {
        request_id: id.into(),
        workspace_id: workspace.into(),
        session_id: "sess-claude-host".into(),
        session_label: "claude".into(),
        screen: Editor::ID.into(),
        title: "Open the draft".into(),
        target: BTreeMap::new(),
        view: None,
        load: AgentLoad::Auto,
        opened_by_session: false,
        expires_at_ms: 31_000,
        draft: Vec::new(),
        action: None,
        result_id: None,
    }
}

/// A draft for the saved item `item`, or for a new form.
pub(super) fn draft(id: &str, workspace: &str, item: Option<&str>, opened_by_session: bool) -> AgentRequest {
    let field = AgentField {
        name: "name".into(),
        label: "Name".into(),
        kind: AgentFieldKind::Text,
        role: AgentFieldRole::None,
        syntax: String::new(),
        value: AgentValue::Text("acme".into()),
    };
    let target = item.map(|item| ("id".to_owned(), item.to_owned())).into_iter().collect();
    AgentRequest { target, opened_by_session, draft: vec![field], ..request(id, workspace) }
}

impl Rig<'_> {
    pub(super) fn arrive(&mut self, request: AgentRequest) {
        self.requests.update(self.cx, |requests, cx| requests.report(request, cx));
        self.cx.run_until_parked();
    }

    pub(super) fn change(&mut self, change: impl FnOnce(&mut AppFrame, &mut Context<AppFrame>)) {
        self.frame.update(self.cx, change);
        self.cx.run_until_parked();
    }

    /// The active slot shows this session, as after a click on it in the sidebar.
    pub(super) fn on_session(&mut self, session: &str) {
        self.change(|frame, cx| {
            assert!(frame.grid.set_session(frame.grid.active(), session));
            frame.grid_changed(cx);
        });
    }

    pub(super) fn watched(&mut self) -> Option<String> {
        self.requests.read_with(self.cx, |requests, _| requests.watched().map(str::to_owned))
    }

    pub(super) fn workspace_shown(&mut self) -> String {
        self.watched().unwrap_or_default()
    }

    pub(super) fn kinds(&mut self) -> Vec<SlotKind> {
        self.frame.read_with(self.cx, |frame, _| frame.grid.slots().iter().map(|slot| slot.kind).collect())
    }

    pub(super) fn active(&mut self) -> SlotId {
        self.frame.read_with(self.cx, |frame, _| frame.grid.active())
    }

    pub(super) fn shown(&mut self) -> Vec<String> {
        self.editor.read_with(self.cx, |editor, _| editor.shown.iter().map(|request| request.request_id.clone()).collect())
    }

    pub(super) fn asking(&mut self) -> Vec<String> {
        self.requests.read_with(self.cx, |requests, _| requests.asking().map(|request| request.request_id.clone()).collect())
    }

    pub(super) fn held(&mut self) -> usize {
        self.requests.read_with(self.cx, |requests, _| requests.held().count())
    }

    pub(super) fn said(&mut self) -> Vec<String> {
        self.frame.read_with(self.cx, |frame, _| frame.finder.said.clone())
    }

    pub(super) fn unsaved(&mut self, unsaved: bool) {
        self.editor.update(self.cx, |editor, _| editor.unsaved = unsaved);
    }
}

/// Six slots, each taken: nowhere to put another.
pub(super) fn fill(frame: &mut AppFrame, cx: &mut Context<AppFrame>) {
    let first = frame.grid.active();
    let middle = frame.grid.split(first, Split::Right).unwrap();
    let last = frame.grid.split(middle, Split::Right).unwrap();
    for id in [first, middle, last] {
        frame.grid.split(id, Split::Down).unwrap();
    }
    let slots: Vec<SlotId> = frame.grid.slots().into_iter().map(|slot| slot.id).collect();
    let others: Vec<SlotId> = slots.into_iter().filter(|id| *id != first).collect();
    for (id, kind) in others.iter().zip([SlotKind::Inbox, SlotKind::Vault, SlotKind::Code, SlotKind::Database]) {
        let _ = frame.grid.open_kind(*id, kind);
    }
    let shown = frame.grid.shown_sessions();
    let another = sample_data::SESSIONS.iter().find(|session| !shown.iter().any(|id| id == session.id)).unwrap();
    let _ = frame.grid.open_kind(others[4], SlotKind::Session);
    assert!(frame.grid.set_session(others[4], another.id));
    frame.grid.focus(first);
    frame.grid_changed(cx);
}
