//! The check a module's test runs on its `AgentScreen` (FUG-515). It drives the view as the frame and the user do:
//! every deciding field, saves that fail and one that works, two fills in a row, two refusals and a lock. What it
//! cannot check heads `agent_screen.rs`. For tests only.
//!
//! Owner: the store crate. Callers: the tests of each module's screen.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use fugue_hostlink::{AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentValue};
use gpui::{Context, Entity, VisualTestContext, Window};

use crate::agent_fill::AgentFill;
use crate::agent_screen::AgentScreen;
use crate::agent_value::FieldValue;

/// A field that decides where a stored secret is sent, or what is trusted there.
pub struct Deciding {
    pub field: &'static str,
    pub role: AgentFieldRole,
    /// A value the saved item does not have, as the agent sends it.
    pub sent: &'static str,
    /// What `holds` gives for it once it is in the form.
    pub held: &'static str,
}

/// What the check needs to know of one screen.
pub struct ScreenCase<S> {
    /// One of the view's ids.
    pub screen: &'static str,
    /// A saved item of it that has its secrets stored: its target.
    pub item: BTreeMap<String, String>,
    /// Every deciding field of the form.
    pub deciding: Vec<Deciding>,
    /// A field that decides nothing, with a value the item does not have.
    pub plain: (&'static str, &'static str),
    /// A field and a value the form cannot take.
    pub untakable: (&'static str, &'static str),
    /// A target the screen refuses, such as that of an item it does not have.
    pub refused: BTreeMap<String, String>,
    /// Puts `value` into `field` as the user's typing does.
    pub edit: fn(&mut S, &str, &str, &mut Window, &mut Context<S>),
    /// What Save does; with `true` the write fails, as when the host refuses it. Says of each secret of `secrets`, in
    /// its order, whether it was dropped.
    pub save: fn(&mut S, bool, &mut Window, &mut Context<S>) -> Vec<bool>,
    /// Lets what the screen waits for happen: its reads and writes.
    pub settle: fn(&mut VisualTestContext),
}

struct Check<'a, S> {
    view: &'a Entity<S>,
    case: &'a ScreenCase<S>,
    cx: &'a mut VisualTestContext,
}

impl<S: AgentScreen> Check<'_, S> {
    fn request(&self, id: &str, draft: &[(&str, AgentFieldRole, &str)]) -> Rc<AgentRequest> {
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
            screen: self.case.screen.into(),
            title: String::new(),
            target: self.case.item.clone(),
            view: None,
            load: AgentLoad::Auto,
            opened_by_session: true,
            expires_at_ms: i64::MAX,
            draft: draft.iter().map(field).collect(),
            action: None,
            result_id: None,
        })
    }

    /// Hands `request` to the screen with a fill made as the frame makes it.
    fn hand(&mut self, request: Rc<AgentRequest>) {
        let view = self.view.clone();
        self.cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let place = view.target_is_place(&request, cx);
                view.show(AgentFill::new(request, place), window, cx);
            })
        });
        (self.case.settle)(self.cx);
    }

    fn show(&mut self, id: &str, draft: &[(&str, AgentFieldRole, &str)]) {
        self.hand(self.request(id, draft));
        assert_eq!(self.showing(), Some((id.to_owned(), false)), "show keeps the fill and `showing` gives it");
    }

    /// The request of the fill on the page, and whether it was refused since.
    fn showing(&mut self) -> Option<(String, bool)> {
        self.view.read_with(self.cx, |view, cx| view.showing(cx).map(|fill| (fill.request().request_id.clone(), fill.is_refused())))
    }

    fn holds(&mut self, field: &str) -> Option<FieldValue> {
        self.view.read_with(self.cx, |view, cx| view.holds(field, cx))
    }

    fn marked(&mut self, field: &str) -> bool {
        self.view.read_with(self.cx, |view, cx| view.showing(cx).is_some_and(|fill| fill.is_agents(field)))
    }

    fn saved(&mut self, field: &str) -> String {
        let probe = self.request("probe", &[]);
        match self.view.read_with(self.cx, |view, cx| view.saved(&probe, field, cx)) {
            Some(FieldValue::Text(text)) => text,
            _ => panic!("`saved` does not give a text for `{field}` of the item of the case"),
        }
    }

    /// The user types into `field`.
    fn edit(&mut self, field: &str, value: &str) {
        let notified = Rc::new(Cell::new(false));
        let (view, edit, seen) = (self.view.clone(), self.case.edit, notified.clone());
        let watch = self.cx.update(|_, cx| cx.observe(&view, move |_, _| seen.set(true)));
        self.cx.run_until_parked();
        notified.set(false);
        self.cx.update(|window, cx| view.update(cx, |view, cx| edit(view, field, value, window, cx)));
        (self.case.settle)(self.cx);
        drop(watch);
        assert!(notified.get(), "the view does not notify after an edit of `{field}`");
    }

    /// Saves, and checks that every stored secret with no new one typed is `dropped`, or that none is.
    fn save(&mut self, fails: bool, dropped: bool, when: &str) {
        let probe = self.request("probe", &[]);
        let secrets = self.view.read_with(self.cx, |view, cx| view.secrets(&probe, cx));
        let (view, save) = (self.view.clone(), self.case.save);
        let told = self.cx.update(|window, cx| view.update(cx, |view, cx| save(view, fails, window, cx)));
        (self.case.settle)(self.cx);
        assert_eq!(told.len(), secrets.len(), "Save says one thing for each secret");
        assert!(secrets.iter().any(|secret| secret.stored && !secret.typed), "the item of the case has its secrets stored");
        for (at, (secret, told)) in secrets.iter().zip(told).enumerate() {
            if secret.stored && !secret.typed {
                assert_eq!(told, dropped, "secret {at} {when}");
            }
        }
    }

    fn lock(&mut self) {
        let view = self.view.clone();
        self.cx.update(|window, cx| view.update(cx, |view, cx| view.lock(window, cx)));
        (self.case.settle)(self.cx);
        assert_eq!(self.showing(), None, "nothing of a request is kept through a lock");
        let fields: Vec<&str> = self.case.deciding.iter().map(|each| each.field).chain([self.case.plain.0]).collect();
        for field in fields {
            let held = self.holds(field);
            assert!(held.is_none() || held == Some("".into()), "the input of `{field}` still holds a value after a lock");
        }
        let probe = self.request("locked", &[]);
        let (typed, unsaved) = self
            .view
            .read_with(self.cx, |view, cx| (view.secrets(&probe, cx).iter().any(|secret| secret.typed), view.holds_unsaved(&probe, cx)));
        assert!(!typed && !unsaved, "a typed secret or unsaved work is kept through a lock");
    }

    /// One deciding field alone: the secret goes while it differs from the saved value, whoever typed it.
    fn deciding(&mut self, each: &Deciding) {
        let Deciding { field, role, sent, held } = *each;
        self.lock();
        let saved = self.saved(field);
        assert!(saved != sent && saved != held, "the case's value of `{field}` is the saved one");
        self.show(field, &[(field, role, sent)]);
        assert_eq!(self.holds(field), Some(held.into()), "the draft is in the form, in the shape `holds` gives");
        assert!(self.marked(field), "`{field}` lost its mark though the user changed nothing");
        let probe = self.request("probe", &[]);
        assert!(self.view.read_with(self.cx, |view, cx| view.holds_unsaved(&probe, cx)), "a draft is not saved work");
        self.save(true, true, "was kept though the agent changed where it goes");
        assert_eq!(self.showing(), Some((field.to_owned(), false)), "a save that failed keeps the fill");
        self.save(true, true, "was kept at the second try of a save that failed");
        self.edit(field, &saved);
        assert!(!self.marked(field), "`{field}` keeps its mark after the user's edit");
        self.save(true, false, "was dropped though the user typed the saved value back");
        self.edit(field, sent);
        self.save(true, true, "was kept though the user typed the other value");
    }
}

/// Panics where `view` breaks the contract of `AgentScreen`.
pub fn agent_screen_contract<S: AgentScreen>(view: &Entity<S>, case: &ScreenCase<S>, cx: &mut VisualTestContext) {
    assert!(S::IDS.contains(&case.screen), "the case names a screen of the view");
    let Some(first) = case.deciding.first() else { panic!("the case names no deciding field") };
    let (plain, renamed) = case.plain;
    let mut check = Check { view, case, cx };
    for each in &case.deciding {
        check.deciding(each);
    }

    // A draft goes over the saved item, never over an earlier draft.
    check.lock();
    let saved = check.saved(first.field);
    assert!(check.saved(plain) != renamed, "the case's value of `{plain}` is the saved one");
    check.show("first", &[(first.field, first.role, first.sent)]);
    check.show("second", &[(plain, AgentFieldRole::None, renamed)]);
    assert_eq!(check.holds(first.field), Some(saved.as_str().into()), "an earlier draft is still in the form");
    assert_eq!(check.holds(plain), Some(renamed.into()));

    // A refusal leaves the form as it was, whether the item or a value of the draft is what cannot be taken.
    let moved = (first.field, first.role, first.sent);
    let mut gone = check.request("gone", &[moved]);
    Rc::make_mut(&mut gone).target = case.refused.clone();
    let untakable = (case.untakable.0, AgentFieldRole::None, case.untakable.1);
    for request in [gone, check.request("untakable", &[moved, untakable])] {
        let id = request.request_id.clone();
        check.hand(request);
        let shown = check.showing();
        let refused = shown == Some(("second".to_owned(), false)) || shown == Some((id.clone(), true));
        assert!(refused, "`{id}` was taken: a refused request leaves the page and its fill as they were");
        assert_eq!(check.holds(first.field), Some(saved.as_str().into()), "`{id}`: a refused draft reached the form");
        assert_eq!(check.holds(plain), Some(renamed.into()), "`{id}`: a refused draft reached the form");
    }

    // A save that works drops as well.
    check.lock();
    check.show("last", &[moved]);
    check.save(false, true, "was kept by a save that worked");
    check.lock();
}
