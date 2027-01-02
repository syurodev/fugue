//! What the tests of `agent_screens.rs` stand on: a made-up screen and a window with it on the real frame.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use fugue_store::{
    AgentField, AgentFieldKind, AgentFieldRole, AgentFill, AgentLoad, AgentScreen, AgentStore, AgentValue, FieldValue, SecretState,
    SessionStore, SlotId, Split,
};
use gpui::prelude::*;
use gpui::{TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::*;
use crate::frame::FrameInit;
use crate::{grid_keys, sample_data};

/// The made-up view, with two screens. It stands in the Accounts slot, which this version draws.
#[derive(Default)]
pub(crate) struct Editor {
    pub(crate) shown: Vec<Rc<AgentRequest>>,
    /// The page that is up.
    pub(crate) page: Option<AgentFill>,
    pub(crate) unsaved: bool,
    pub(crate) locked: usize,
    /// What the form holds, by field.
    pub(crate) form: BTreeMap<String, String>,
    /// The item has a stored secret, and the user has typed a new one.
    pub(crate) stored: bool,
    pub(crate) typed: bool,
    /// Takes nothing of the next request.
    pub(crate) refuses: bool,
    /// Its targets are places.
    pub(crate) place: bool,
    /// The saved host, where it is not the usual one, and how many secrets there are, where not one.
    pub(crate) saved_host: Option<String>,
    pub(crate) secrets: usize,
}

impl AgentScreen for Editor {
    const IDS: &'static [&'static str] = &["example.editor", "example.list"];
    const SLOT: SlotKind = SlotKind::Accounts;

    fn show(&mut self, fill: AgentFill, _: &mut Window, cx: &mut Context<Self>) {
        if self.refuses {
            return;
        }
        // A draft that is filled is not saved until the user saves it.
        self.unsaved |= fill.filled();
        self.form = fill
            .request()
            .draft
            .iter()
            .filter_map(|field| match &field.value {
                AgentValue::Text(text) => Some((field.name.clone(), text.clone())),
                AgentValue::List(_) => None,
            })
            .collect();
        self.shown.push(fill.request().clone());
        self.page = Some(fill);
        cx.notify();
    }

    fn holds(&self, field: &str, _: &App) -> Option<FieldValue> {
        self.form.get(field).map(|value| value.as_str().into())
    }

    fn secrets(&self, _: &AgentRequest, _: &App) -> Vec<SecretState> {
        vec![SecretState { stored: self.stored, typed: self.typed }; self.secrets.max(1)]
    }

    fn holds_unsaved(&self, _: &AgentRequest, _: &App) -> bool {
        self.unsaved
    }

    fn showing<'a>(&'a self, _: &'a App) -> Option<&'a AgentFill> {
        self.page.as_ref()
    }

    fn saved(&self, request: &AgentRequest, field: &str, _: &App) -> Option<FieldValue> {
        let item = request.target.get("id")?;
        match field {
            "name" => Some(format!("the saved name of {item}").into()),
            "host" => Some(self.saved_host.as_deref().unwrap_or("db.test").into()),
            _ => None,
        }
    }

    fn target_is_place(&self, _: &AgentRequest, _: &App) -> bool {
        self.place
    }

    fn lock(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.locked += 1;
        self.unsaved = false;
        self.typed = false;
        self.form.clear();
        self.page = None;
        self.shown.clear();
    }
}

pub(crate) const VAULT: u8 = 0;
pub(crate) const DATABASE: u8 = 1;
pub(crate) const CODE: u8 = 2;
/// Two kinds no screen should have: one the grid refuses, and one this version does not draw.
pub(crate) const REFUSED: u8 = 3;
pub(crate) const UNDRAWN: u8 = 4;

/// A made-up view in the slot of another kind.
#[derive(Default)]
pub(crate) struct Board<const K: u8> {
    pub(crate) shown: Vec<String>,
    page: Option<AgentFill>,
    pub(crate) unsaved: bool,
}

impl<const K: u8> AgentScreen for Board<K> {
    const IDS: &'static [&'static str] = match K {
        VAULT => &["example.vault"],
        DATABASE => &["example.database"],
        CODE => &["example.code"],
        REFUSED => &["example.refused"],
        _ => &["example.undrawn"],
    };
    const SLOT: SlotKind = match K {
        VAULT => SlotKind::Vault,
        DATABASE => SlotKind::Database,
        CODE => SlotKind::Code,
        REFUSED => SlotKind::Empty,
        _ => SlotKind::Memory,
    };

    fn show(&mut self, fill: AgentFill, _: &mut Window, _: &mut Context<Self>) {
        self.shown.push(fill.request().request_id.clone());
        self.page = Some(fill);
    }

    fn holds(&self, _: &str, _: &App) -> Option<FieldValue> {
        None
    }

    fn secrets(&self, _: &AgentRequest, _: &App) -> Vec<SecretState> {
        Vec::new()
    }

    fn holds_unsaved(&self, _: &AgentRequest, _: &App) -> bool {
        self.unsaved
    }

    fn showing<'a>(&'a self, _: &'a App) -> Option<&'a AgentFill> {
        self.page.as_ref()
    }

    fn lock(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.shown.clear();
        self.page = None;
    }
}

pub(crate) struct Rig<'a> {
    pub(crate) frame: Entity<AppFrame>,
    pub(crate) editor: Entity<Editor>,
    pub(crate) requests: Entity<AgentStore>,
    pub(crate) store: Entity<SessionStore>,
    pub(crate) cx: &'a mut VisualTestContext,
}

pub(crate) fn open_window<'a>(store: &Entity<SessionStore>, id: &'static str, cx: &'a mut TestAppContext) -> Rig<'a> {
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
        frame.agent.screens.clear();
        frame.add_screen(registered, cx);
        let requests = frame.window_state.read(cx).agent().clone();
        requests.update(cx, |requests, cx| requests.on_test_clock(1_000, cx));
        frame.sync_agent(cx);
        requests
    });
    cx.run_until_parked();
    Rig { frame, editor, requests, store: store.clone(), cx }
}

pub(crate) fn demo(cx: &mut TestAppContext) -> Entity<SessionStore> {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    cx.new(|cx| SessionStore::demo(sample_data::workspaces(), sample_data::ACTIVE_SESSION_ID, cx))
}

pub(crate) fn request(id: &str, workspace: &str) -> AgentRequest {
    AgentRequest {
        request_id: id.into(),
        workspace_id: workspace.into(),
        session_id: "sess-claude-host".into(),
        session_label: "claude".into(),
        screen: Editor::IDS[0].into(),
        title: "Open the draft".into(),
        target: BTreeMap::new(),
        view: None,
        load: AgentLoad::Auto,
        opened_by_session: false,
        expires_at_ms: 31_000,
        draft: Vec::new(),
        action: None,
        result_id: None,
        vault: Default::default(),
    }
}

/// A draft for the saved item `item`, or for a new form.
pub(crate) fn draft(id: &str, workspace: &str, item: Option<&str>, opened_by_session: bool) -> AgentRequest {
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
    pub(crate) fn arrive(&mut self, request: AgentRequest) {
        self.requests.update(self.cx, |requests, cx| requests.report(request, cx));
        self.cx.run_until_parked();
    }

    pub(crate) fn change(&mut self, change: impl FnOnce(&mut AppFrame, &mut Context<AppFrame>)) {
        self.frame.update(self.cx, change);
        self.cx.run_until_parked();
    }

    /// The active slot shows this session, as after a click on it in the sidebar.
    pub(crate) fn on_session(&mut self, session: &str) {
        self.change(|frame, cx| {
            assert!(frame.grid.set_session(frame.grid.active(), session));
            frame.grid_changed(cx);
        });
    }

    pub(crate) fn watched(&mut self) -> Option<String> {
        self.requests.read_with(self.cx, |requests, _| requests.watched().map(str::to_owned))
    }

    pub(crate) fn workspace_shown(&mut self) -> String {
        self.watched().unwrap_or_default()
    }

    pub(crate) fn kinds(&mut self) -> Vec<SlotKind> {
        self.frame.read_with(self.cx, |frame, _| frame.grid.slots().iter().map(|slot| slot.kind).collect())
    }

    pub(crate) fn active(&mut self) -> SlotId {
        self.frame.read_with(self.cx, |frame, _| frame.grid.active())
    }

    pub(crate) fn shown(&mut self) -> Vec<String> {
        self.editor.read_with(self.cx, |editor, _| editor.shown.iter().map(|request| request.request_id.clone()).collect())
    }

    pub(crate) fn asking(&mut self) -> Vec<(String, AskReason)> {
        self.requests
            .read_with(self.cx, |requests, _| requests.asking().map(|(request, reason)| (request.request_id.clone(), reason)).collect())
    }

    /// The user's answer to the question about `id`.
    pub(crate) fn answer(&mut self, id: &str, yes: bool) {
        self.requests.update(self.cx, |requests, cx| match yes {
            true => {
                assert!(requests.accept(id, cx), "nothing waits for a yes under this id");
            }
            false => requests.decline(id, cx),
        });
        self.cx.run_until_parked();
    }

    /// The answer to a card the user pressed.
    pub(crate) fn press(&mut self, request: AgentRequest) {
        self.requests.update(self.cx, |requests, cx| requests.report_got(request, cx));
        self.cx.run_until_parked();
    }

    /// Adds a made-up view of another kind beside the editor.
    pub(crate) fn board<const K: u8>(&mut self) -> Entity<Board<K>> {
        let board = self.cx.new(|_| Board::<K>::default());
        let registered = screen(&board);
        self.change(|frame, cx| {
            frame.add_screen(registered, cx);
            frame.sync_agent(cx);
        });
        board
    }

    /// The request a banner in the slot of `kind` would be about.
    pub(crate) fn banner(&mut self, kind: SlotKind) -> Option<Rc<AgentRequest>> {
        self.frame.read_with(self.cx, |frame, cx| frame.agent_shown(kind, cx, |_, fill| fill.request().clone()))
    }

    pub(crate) fn banner_id(&mut self, kind: SlotKind) -> Option<String> {
        self.banner(kind).map(|request| request.request_id.clone())
    }

    /// True while the record of `id` is kept.
    pub(crate) fn kept(&mut self, id: &str) -> bool {
        self.requests.read_with(self.cx, |requests, _| requests.shown(id).is_some())
    }

    /// The user saves, or leaves, the page the editor is on.
    pub(crate) fn leave_page(&mut self) {
        self.editor.update(self.cx, |editor, cx| {
            (editor.page, editor.unsaved) = (None, false);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    pub(crate) fn held(&mut self) -> usize {
        self.requests.read_with(self.cx, |requests, _| requests.held().count())
    }

    pub(crate) fn said(&mut self) -> Vec<String> {
        self.frame.read_with(self.cx, |frame, _| frame.finder.said.clone())
    }

    pub(crate) fn unsaved(&mut self, unsaved: bool) {
        self.editor.update(self.cx, |editor, _| editor.unsaved = unsaved);
    }
}

/// Six slots, each taken: nowhere to put another.
pub(crate) fn fill(frame: &mut AppFrame, cx: &mut Context<AppFrame>) {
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
