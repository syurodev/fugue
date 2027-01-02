//! The check a module's test runs on its `AgentScreen` (FUG-515): two fills in a row, a draft that is not saved, a
//! refusal, a lock, and Save after the agent changed an endpoint. It drives the view as the frame does. For tests
//! only.
//!
//! Owner: the store crate. Callers: the tests of each module's screen.

use std::collections::BTreeMap;
use std::rc::Rc;

use fugue_hostlink::{AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentValue};
use gpui::{Context, Entity, VisualTestContext, Window};

use crate::agent_fill::AgentFill;
use crate::agent_screen::AgentScreen;
use crate::agent_value::FieldValue;

/// What the check needs to know of one screen.
pub struct ScreenCase {
    /// One of the view's ids.
    pub screen: &'static str,
    /// A saved item of it that has a stored secret: its target.
    pub item: BTreeMap<String, String>,
    /// A field that decides where that secret is sent, with a value the item does not have, in the shape `holds` gives.
    pub endpoint: (&'static str, &'static str),
    /// A field that decides nothing, with a value the item does not have.
    pub plain: (&'static str, &'static str),
    /// A target the screen refuses, such as that of an item it does not have.
    pub refused: BTreeMap<String, String>,
}

fn request(case: &ScreenCase, id: &str, draft: &[(&str, AgentFieldRole, &str)]) -> Rc<AgentRequest> {
    let field = |(name, role, value): &(&str, AgentFieldRole, &str)| AgentField {
        name: (*name).to_owned(),
        label: (*name).to_owned(),
        kind: AgentFieldKind::Text,
        role: *role,
        syntax: String::new(),
        value: AgentValue::Text((*value).to_owned()),
    };
    Rc::new(AgentRequest {
        request_id: id.into(),
        workspace_id: "contract".into(),
        session_id: "contract".into(),
        session_label: "agent".into(),
        screen: case.screen.into(),
        title: String::new(),
        target: case.item.clone(),
        view: None,
        load: AgentLoad::Auto,
        opened_by_session: true,
        expires_at_ms: i64::MAX,
        draft: draft.iter().map(field).collect(),
        action: None,
        result_id: None,
    })
}

struct Check<'a, S> {
    view: &'a Entity<S>,
    case: &'a ScreenCase,
    cx: &'a mut VisualTestContext,
}

impl<S: AgentScreen> Check<'_, S> {
    fn show(&mut self, id: &str, draft: &[(&str, AgentFieldRole, &str)]) {
        let request = request(self.case, id, draft);
        let view = self.view.clone();
        self.cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let fill = AgentFill::new(request.clone(), |field| view.saved(&request, field, cx));
                view.show(fill, window, cx);
            })
        });
        self.cx.run_until_parked();
        assert_eq!(self.showing().as_deref(), Some(id), "show keeps the fill and `showing` gives it");
    }

    /// A draft for the refused target, which the screen must not take.
    fn refuse(&mut self, draft: &[(&str, AgentFieldRole, &str)]) {
        let mut request = request(self.case, "refused", draft);
        Rc::make_mut(&mut request).target = self.case.refused.clone();
        let view = self.view.clone();
        self.cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let fill = AgentFill::new(request.clone(), |field| view.saved(&request, field, cx));
                view.show(fill, window, cx);
            })
        });
        self.cx.run_until_parked();
    }

    fn showing(&mut self) -> Option<String> {
        self.view.read_with(self.cx, |view, cx| view.showing(cx).map(|fill| fill.request().request_id.clone()))
    }

    fn holds(&mut self, field: &str) -> Option<FieldValue> {
        self.view.read_with(self.cx, |view, cx| view.holds(field, cx))
    }

    fn lock(&mut self) {
        let view = self.view.clone();
        self.cx.update(|window, cx| view.update(cx, |view, cx| view.lock(window, cx)));
        self.cx.run_until_parked();
        assert_eq!(self.showing(), None, "nothing of a request is kept through a lock");
        for field in [self.case.endpoint.0, self.case.plain.0] {
            let held = self.holds(field);
            let empty = held.is_none() || held == Some("".into());
            assert!(empty, "the input of `{field}` still holds a value after a lock");
        }
        let probe = request(self.case, "locked", &[]);
        let (typed, unsaved) = self
            .view
            .read_with(self.cx, |view, cx| (view.secrets(&probe, cx).iter().any(|secret| secret.typed), view.holds_unsaved(&probe, cx)));
        assert!(!typed && !unsaved, "a typed secret or unsaved work is kept through a lock");
    }

    fn save(&mut self, save: &impl Fn(&mut S, &mut Window, &mut Context<S>) -> bool) -> bool {
        let view = self.view.clone();
        let dropped = self.cx.update(|window, cx| view.update(cx, |view, cx| save(view, window, cx)));
        self.cx.run_until_parked();
        dropped
    }
}

/// Panics where `view` breaks the contract of `AgentScreen`. `save` does what the module's Save button does and says
/// whether it dropped the stored secret.
pub fn agent_screen_contract<S: AgentScreen>(
    view: &Entity<S>,
    case: &ScreenCase,
    save: impl Fn(&mut S, &mut Window, &mut Context<S>) -> bool,
    cx: &mut VisualTestContext,
) {
    assert!(S::IDS.contains(&case.screen), "the case names a screen of the view");
    let ((endpoint, moved), (plain, renamed)) = (case.endpoint, case.plain);
    let (aim, text) = (AgentFieldRole::Endpoint, AgentFieldRole::None);
    let mut check = Check { view, case, cx };
    check.lock();
    let probe = request(case, "probe", &[]);
    let saved = view.read_with(check.cx, |view, cx| (view.saved(&probe, endpoint, cx), view.saved(&probe, plain, cx)));
    let (Some(saved_endpoint), Some(saved_plain)) = saved else { panic!("`saved` does not know the item of the case") };
    assert!(saved_endpoint != moved.into() && saved_plain != renamed.into(), "the case's values are the saved ones");

    // A draft goes over the saved item, never over an earlier draft.
    check.show("first", &[(endpoint, aim, moved)]);
    assert_eq!(check.holds(endpoint), Some(moved.into()), "the draft is in the form, in the shape `holds` gives");
    let (unsaved, secrets) = view.read_with(check.cx, |view, cx| (view.holds_unsaved(&probe, cx), view.secrets(&probe, cx)));
    assert!(unsaved, "a draft that is not saved is not written over without a yes");
    assert!(secrets.iter().any(|secret| secret.stored && !secret.typed), "the item of the case has a stored secret");
    check.show("second", &[(plain, text, renamed)]);
    assert_eq!(check.holds(endpoint), Some(saved_endpoint.clone()), "the endpoint of an earlier draft is still in the form");
    assert_eq!(check.holds(plain), Some(renamed.into()));

    // A refusal leaves the page as it was, and with it the fill its banner is drawn from.
    check.refuse(&[(endpoint, aim, moved)]);
    assert_eq!(check.showing().as_deref(), Some("second"), "a refused request took the place of the fill on the page");
    assert_eq!(check.holds(plain), Some(renamed.into()), "a refused draft reached the form");
    assert_eq!(check.holds(endpoint), Some(saved_endpoint), "a refused draft reached the form");
    assert!(!check.save(&save), "Save dropped the secret though the endpoint is the saved one");

    check.lock();
    check.show("third", &[(endpoint, aim, moved)]);
    assert!(check.save(&save), "Save kept the secret though the agent changed where it is sent");
}
