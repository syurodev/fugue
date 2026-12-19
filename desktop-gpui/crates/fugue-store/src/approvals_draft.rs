//! The answer being written to a question request (FUG-418): what is chosen and typed per question, whether the host's rule for
//! it holds, and the answer it builds. Pure state: no GPUI and no call, so every rule is a plain test.
//!
//! The rules are the host's, carried on each `QuestionForm` (its `requirement`, `max_text_bytes`); nothing here words or invents one.
//! The text a question takes is kept here (it is the user's answer, never logged: `Debug` prints counts). A secret value is not:
//! its field lives in the view, only its byte length is kept here to apply the rule, and the value is read once, when the answer
//! is built, into a `SecretText`. A draft forgets a typed length after sending, on a lost call and when the vault locks.

use fugue_hostlink::{QuestionForm, QuestionReply, Requirement, SaveTarget, SecretReply, SecretScope, SecretText};

/// How a secret question is answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SecretMode {
    /// A value typed once, optionally saved to the vault.
    #[default]
    Enter,
    /// A secret already in the vault, by id.
    Saved,
}

#[derive(Clone, Default)]
pub struct QuestionDraft {
    /// The options chosen, in the order they were chosen.
    pub options: Vec<String>,
    pub text: String,
    pub mode: SecretMode,
    /// The byte length of the typed secret value (the value itself stays in the view's field).
    pub secret_len: usize,
    pub picked: Option<String>,
    pub save: bool,
    pub save_name: String,
    pub save_scope: SecretScope,
}

impl std::fmt::Debug for QuestionDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionDraft")
            .field("options", &self.options.len())
            .field("text_bytes", &self.text.len())
            .field("secret_len", &self.secret_len)
            .finish_non_exhaustive()
    }
}

/// One draft per question of the card, in the card's order.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    questions: Vec<(String, QuestionDraft)>,
}

impl Draft {
    pub fn new(forms: &[QuestionForm]) -> Self {
        Self { questions: forms.iter().map(|f| (f.question_id.clone(), QuestionDraft::default())).collect() }
    }

    pub fn get(&self, question_id: &str) -> Option<&QuestionDraft> {
        self.questions.iter().find(|(id, _)| id == question_id).map(|(_, d)| d)
    }

    fn at(&mut self, question_id: &str) -> Option<&mut QuestionDraft> {
        self.questions.iter_mut().find(|(id, _)| id == question_id).map(|(_, d)| d)
    }

    /// Chooses or unchooses an option. A single-choice question holds at most one.
    pub fn toggle_option(&mut self, question_id: &str, option_id: &str, multi: bool) {
        let Some(d) = self.at(question_id) else { return };
        if let Some(i) = d.options.iter().position(|o| o == option_id) {
            d.options.remove(i);
            return;
        }
        if !multi {
            d.options.clear();
        }
        d.options.push(option_id.to_owned());
    }

    pub fn set_text(&mut self, question_id: &str, text: String) {
        if let Some(d) = self.at(question_id) {
            d.text = text;
        }
    }

    /// The typed secret value's length changed. A value is typed in "enter" mode only.
    pub fn set_secret_len(&mut self, question_id: &str, len: usize) {
        if let Some(d) = self.at(question_id) {
            d.secret_len = len;
        }
    }

    /// Switching mode drops the typed value (the view empties its field) so a value is never kept out of sight.
    pub fn set_mode(&mut self, question_id: &str, mode: SecretMode) {
        if let Some(d) = self.at(question_id) {
            if d.mode != mode {
                d.secret_len = 0;
            }
            d.mode = mode;
        }
    }

    pub fn pick(&mut self, question_id: &str, secret_id: Option<String>) {
        if let Some(d) = self.at(question_id) {
            d.picked = secret_id;
        }
    }

    pub fn set_save(&mut self, question_id: &str, save: bool) {
        if let Some(d) = self.at(question_id) {
            d.save = save;
        }
    }

    pub fn set_save_name(&mut self, question_id: &str, name: String) {
        if let Some(d) = self.at(question_id) {
            d.save_name = name;
        }
    }

    /// The workspace scope is taken only when the host named the session's workspace (`workspace_id` is not empty).
    pub fn set_save_scope(&mut self, form: &QuestionForm, scope: SecretScope) {
        let known = form.secret_form.as_ref().is_some_and(|s| !s.workspace_id.is_empty());
        if let Some(d) = self.at(&form.question_id) {
            d.save_scope = if scope == SecretScope::Workspace && !known { SecretScope::Global } else { scope };
        }
    }

    /// Every typed secret value is gone from the view: forget its length. A saved secret's pick stays.
    pub fn clear_secret_values(&mut self) {
        for (_, d) in &mut self.questions {
            d.secret_len = 0;
        }
    }

    /// The vault locked: a value, a pick and a save request are all dropped, since the list they came from is unreadable.
    pub fn on_vault_locked(&mut self) {
        for (_, d) in &mut self.questions {
            d.secret_len = 0;
            d.picked = None;
            d.save = false;
        }
    }

    /// Whether every question's rule holds. `listed` says whether a saved secret is still offered for the card.
    pub fn can_submit(&self, forms: &[QuestionForm], listed: &dyn Fn(&str) -> bool) -> bool {
        !forms.is_empty() && forms.iter().all(|f| self.get(&f.question_id).is_some_and(|d| rule_holds(f, d, listed)))
    }

    /// The answer, or `None` unless every rule holds. `read_secret` returns the value typed for a question, read once from its
    /// field, and is asked only for a question answered by a typed value.
    pub fn replies(
        &self,
        forms: &[QuestionForm],
        listed: &dyn Fn(&str) -> bool,
        mut read_secret: impl FnMut(&str) -> SecretText,
    ) -> Option<Vec<QuestionReply>> {
        if !self.can_submit(forms, listed) {
            return None;
        }
        let mut out = Vec::with_capacity(forms.len());
        for f in forms {
            let d = self.get(&f.question_id)?;
            let options: Vec<String> = f.options.iter().filter(|o| d.options.contains(&o.id)).map(|o| o.id.clone()).collect();
            let reply = if f.requirement == Requirement::Secret {
                let secret = match (d.mode, &d.picked) {
                    (SecretMode::Saved, Some(id)) => SecretReply::Saved { secret_id: id.clone() },
                    _ => {
                        let scope_id = f.secret_form.as_ref().map(|s| s.workspace_id.clone()).unwrap_or_default();
                        let save = d.save.then(|| SaveTarget { name: d.save_name.trim().to_owned(), scope: d.save_scope, scope_id });
                        SecretReply::Direct { value: read_secret(&f.question_id), save }
                    }
                };
                QuestionReply { question_id: f.question_id.clone(), option_ids: Vec::new(), text: String::new(), secret: Some(secret) }
            } else {
                let text = if f.accepts_text { d.text.clone() } else { String::new() };
                QuestionReply { question_id: f.question_id.clone(), option_ids: options, text, secret: None }
            };
            out.push(reply);
        }
        Some(out)
    }
}

/// Whether the text (or the typed secret value) is over the host's limit: the card then shows `too_long_message`.
pub fn too_long(form: &QuestionForm, draft: &QuestionDraft) -> bool {
    let bytes = if form.requirement == Requirement::Secret { draft.secret_len } else { draft.text.len() };
    form.max_text_bytes > 0 && bytes > form.max_text_bytes
}

/// The host's rule for one question (see `QuestionForm` in the proto). Text over the limit is invalid in every case.
fn rule_holds(f: &QuestionForm, d: &QuestionDraft, listed: &dyn Fn(&str) -> bool) -> bool {
    if too_long(f, d) {
        return false;
    }
    let chosen = f.options.iter().filter(|o| d.options.contains(&o.id)).count();
    let has_text = !d.text.is_empty();
    match f.requirement {
        Requirement::OptionOrText => has_text || chosen == 1,
        Requirement::OptionsOrText => has_text || chosen >= 1,
        Requirement::Text => has_text,
        Requirement::Option => chosen == 1,
        Requirement::Options => chosen >= 1,
        Requirement::Secret => match d.mode {
            SecretMode::Saved => d.picked.as_deref().is_some_and(listed),
            SecretMode::Enter => d.secret_len > 0 && (!d.save || !d.save_name.trim().is_empty()),
        },
        Requirement::Unanswerable => false,
    }
}
