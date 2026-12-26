//! What a card holds, with the names of the Host API's `ApprovalCard`.

/// The card of one pending request.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ApprovalCard {
    pub title: String,
    pub summary: String,
    pub summary_truncated: bool,
    pub risk: CardRisk,
    pub actions: Vec<CardAction>,
    pub preview: CardPreview,
    pub worker_label: String,
    pub prompt: String,
    pub prompt_truncated: bool,
    /// Hidden characters were escaped somewhere on the card.
    pub has_hidden_characters: bool,
    /// Strong right-to-left characters were escaped somewhere on the card.
    pub has_rtl_characters: bool,
    /// A token mixes scripts, carries an overlay mark, or holds right-to-left letters.
    pub mixed_script: bool,
    pub kind: &'static str,
    pub heading: &'static str,
    pub body: String,
    pub body_truncated: bool,
    pub questions: Vec<QuestionForm>,
    pub cancel: Option<CardAction>,
    pub submit_label: &'static str,
    pub deny_note_max_bytes: usize,
    pub answering_label: &'static str,
    pub team_proposal_note: &'static str,
}

/// The risk shown on a card.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CardRisk {
    pub level: &'static str,
    pub careful: bool,
    pub label: String,
    pub tone: &'static str,
}

/// One answer button: the outcome and the option id go to the answer as given.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CardAction {
    pub id: String,
    pub label: String,
    pub outcome: &'static str,
    pub option_id: String,
    pub emphasis: &'static str,
    pub explanation: String,
}

/// The bounded, escaped view of the request's input.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CardPreview {
    pub text: String,
    pub language: &'static str,
    pub full_input: String,
    /// The whole input is the request's detail byte for byte, so `full_input` is left empty.
    pub full_input_is_detail: bool,
    /// `full_input` was dropped to keep the response in its budget.
    pub full_input_omitted: bool,
    pub hidden_field_count: usize,
    pub has_hidden_characters: bool,
    pub has_rtl_characters: bool,
    pub text_truncated: bool,
    pub full_input_truncated: bool,
}

/// One question of a question request with its answer rules.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct QuestionForm {
    pub question_id: String,
    pub header: String,
    pub header_truncated: bool,
    pub prompt: String,
    pub prompt_truncated: bool,
    pub options: Vec<QuestionFormOption>,
    pub multi_select: bool,
    pub accepts_text: bool,
    pub secret: bool,
    pub max_text_bytes: usize,
    pub too_long_message: String,
    pub text_placeholder: &'static str,
    pub requirement: &'static str,
    pub secret_form: Option<SecretForm>,
}

/// One escaped choice; the id is raw.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct QuestionFormOption {
    pub id: String,
    pub label: String,
    pub label_truncated: bool,
    pub description: String,
    pub description_truncated: bool,
}

/// The wording and rule of a secret question.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretForm {
    pub requirement_text: String,
    pub value_label: &'static str,
    pub value_placeholder: &'static str,
    pub save_label: &'static str,
    pub name_label: &'static str,
    pub name_placeholder: &'static str,
    pub scope_label: &'static str,
    pub scope_global_label: &'static str,
    pub scope_workspace_label: &'static str,
    pub workspace_id: String,
    pub enter_mode_label: &'static str,
    pub saved_mode_label: &'static str,
    pub no_saved_secrets_text: &'static str,
}
