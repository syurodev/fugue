//! The input fields of the Inbox's question cards (FUG-418): one set per pending question request, made when the request first
//! shows and dropped (secret fields emptied first) when it goes. A field's text is mirrored into the request's draft on every
//! change, so the store holds what the host's rules are applied to; a secret field mirrors only its byte length, and the value
//! stays in the field until it is read once to send.

use fugue_store::{ApprovalEntry, CardKind, QuestionForm, Requirement, SecretText};
use gpui::{App, AppContext as _, Context, Entity, Window};
use gpui_component::input::{InputEvent, InputState};

use crate::inbox_slot::InboxSlotView;

pub(crate) struct QuestionInputs {
    pub question_id: String,
    /// Free text, when the question accepts it.
    pub text: Option<Entity<InputState>>,
    /// The value of a secret question, masked.
    pub secret: Option<Entity<InputState>>,
    /// The name to save a typed secret under.
    pub name: Option<Entity<InputState>>,
}

pub(crate) struct CardInputs {
    /// The forms the fields were made for: they are made again when the host's form differs in any way.
    pub forms: Vec<QuestionForm>,
    pub questions: Vec<QuestionInputs>,
}

impl CardInputs {
    pub fn question(&self, question_id: &str) -> Option<&QuestionInputs> {
        self.questions.iter().find(|q| q.question_id == question_id)
    }

    /// True while the input method holds an uncommitted composition in any of the card's fields.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.questions.iter().flat_map(|q| [&q.text, &q.secret, &q.name]).flatten().any(|field| field.read(cx).is_composing())
    }

    /// Empties every secret field.
    pub fn clear_secrets(&self, window: &mut Window, cx: &mut App) {
        for field in self.questions.iter().filter_map(|q| q.secret.as_ref()) {
            field.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    /// The value typed for a question, read from the field's borrowed buffer into a `SecretText`: the one copy.
    pub fn read_secret(&self, question_id: &str, cx: &App) -> SecretText {
        let Some(field) = self.question(question_id).and_then(|q| q.secret.as_ref()) else { return SecretText::new(String::new()) };
        let rope = field.read(cx).text();
        SecretText::from_chunks(rope.len(), rope.chunks())
    }
}

pub(crate) fn wants_inputs(entry: &ApprovalEntry) -> bool {
    entry.request.card.kind == CardKind::Question && !entry.request.card.questions.is_empty()
}

fn field(placeholder: &str, masked: bool, window: &mut Window, cx: &mut Context<InboxSlotView>) -> Entity<InputState> {
    let placeholder = placeholder.to_owned();
    cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder))
}

impl InboxSlotView {
    /// Makes the fields of each question request that has none and drops the ones of a request that went.
    pub(crate) fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted: Vec<(String, Vec<QuestionForm>)> = {
            let state = self.approvals.read(cx).state();
            state.all().filter(|e| wants_inputs(e)).map(|e| (e.request.request_id.clone(), e.request.card.questions.clone())).collect()
        };
        let gone: Vec<String> = self.inputs.keys().filter(|id| !wanted.iter().any(|(w, _)| w == *id)).cloned().collect();
        for id in gone {
            if let Some(inputs) = self.inputs.remove(&id) {
                inputs.clear_secrets(window, cx);
            }
        }
        for (request_id, forms) in wanted {
            if self.inputs.get(&request_id).is_some_and(|c| c.forms == forms) {
                continue;
            }
            if let Some(old) = self.inputs.remove(&request_id) {
                old.clear_secrets(window, cx);
            }
            let questions = forms.iter().map(|f| self.question_inputs(&request_id, f, window, cx)).collect();
            self.inputs.insert(request_id, CardInputs { forms, questions });
        }
    }

    fn question_inputs(&self, request_id: &str, form: &QuestionForm, window: &mut Window, cx: &mut Context<Self>) -> QuestionInputs {
        let (mut text, mut secret, mut name) = (None, None, None);
        if form.requirement == Requirement::Secret {
            let wording = form.secret_form.as_ref();
            let value = field(wording.map_or("", |s| &s.value_placeholder), true, window, cx);
            let id = (request_id.to_owned(), form.question_id.clone());
            cx.subscribe_in(&value, window, move |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let len = input.read(cx).text().len();
                    this.approvals.update(cx, |a, cx| a.edit_draft(&id.0, |d| d.set_secret_len(&id.1, len), cx));
                }
            })
            .detach();
            let save_name = field(wording.map_or("", |s| &s.name_placeholder), false, window, cx);
            let id = (request_id.to_owned(), form.question_id.clone());
            cx.subscribe_in(&save_name, window, move |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let typed = input.read(cx).value().to_string();
                    this.approvals.update(cx, |a, cx| a.edit_draft(&id.0, |d| d.set_save_name(&id.1, typed), cx));
                }
            })
            .detach();
            (secret, name) = (Some(value), Some(save_name));
        } else if form.accepts_text {
            let input = field(&form.text_placeholder, false, window, cx);
            let id = (request_id.to_owned(), form.question_id.clone());
            cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let typed = input.read(cx).value().to_string();
                    this.approvals.update(cx, |a, cx| a.edit_draft(&id.0, |d| d.set_text(&id.1, typed), cx));
                }
            })
            .detach();
            text = Some(input);
        }
        QuestionInputs { question_id: form.question_id.clone(), text, secret, name }
    }
}
