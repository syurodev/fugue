//! An event as the proto carries it.

use std::time::UNIX_EPOCH;

use fugue_proto::generated::fugue::uiactions::v1 as pb;
use fugue_uiactions::{AskedAction, Effect, Field, Kind, Load, Role, UiEvent, Value};
use fugue_vault::Snapshot;

pub(super) fn event(event: UiEvent, vault: &Snapshot) -> pb::WatchResponse {
    let mut response = pb::WatchResponse::default();
    *response.event.get_or_insert_default() = message(event, vault);
    response
}

fn action(action: AskedAction) -> pb::UiAction {
    let effect = match action.effect {
        Effect::Read => pb::UiEffect::UI_EFFECT_READ,
        Effect::Change => pb::UiEffect::UI_EFFECT_CHANGE,
    };
    pb::UiAction {
        id: action.id.to_owned(),
        label: action.label.to_owned(),
        effect: effect.into(),
        tells: action.tells,
        tells_when_edited: action.tells_when_edited,
        ..Default::default()
    }
}

/// `vault` is the state the event is handed over in: the app drops it once that has passed.
pub(super) fn message(event: UiEvent, vault: &Snapshot) -> pb::UiEvent {
    let mut wire = pb::UiEvent {
        request_id: event.request_id,
        result_id: event.result_id,
        session_id: event.session_id,
        session_label: event.session_label,
        screen: event.screen.to_owned(),
        title: event.title.to_owned(),
        view: event.view.unwrap_or_default().to_owned(),
        opened_by_session: event.opened_by_session,
        vault_incarnation: vault.incarnation.clone(),
        vault_revision: vault.revision,
        ..Default::default()
    };
    wire.load = match event.load {
        Load::Auto => pb::UiLoad::UI_LOAD_AUTO,
        Load::OnClick => pb::UiLoad::UI_LOAD_ON_CLICK,
    }
    .into();
    wire.target.extend(event.target.iter().map(|(key, value)| (key.to_owned(), value.to_owned())));
    let expires = event.expires_at.duration_since(UNIX_EPOCH).unwrap_or_default();
    let at = wire.expires_at.get_or_insert_default();
    at.seconds = i64::try_from(expires.as_secs()).unwrap_or(i64::MAX);
    at.nanos = i32::try_from(expires.subsec_nanos()).unwrap_or_default();
    wire.draft = event.draft.iter().map(|filled| value(&filled.field, &filled.value)).collect();
    if let Some(asked) = event.action {
        *wire.action.get_or_insert_default() = action(asked);
    }
    wire
}

fn value(field: &Field, value: &Value) -> pb::UiValue {
    let mut wire = pb::UiValue { name: field.name.to_owned(), label: field.label.to_owned(), ..Default::default() };
    wire.kind = match &field.kind {
        Kind::Text => pb::UiFieldKind::UI_FIELD_KIND_TEXT,
        Kind::HostName => pb::UiFieldKind::UI_FIELD_KIND_HOST_NAME,
        Kind::Int { .. } => pb::UiFieldKind::UI_FIELD_KIND_INT,
        Kind::Enum(_) => pb::UiFieldKind::UI_FIELD_KIND_ENUM,
        Kind::Bool => pb::UiFieldKind::UI_FIELD_KIND_BOOL,
        Kind::Path => pb::UiFieldKind::UI_FIELD_KIND_PATH,
        Kind::Ref => pb::UiFieldKind::UI_FIELD_KIND_REF,
        Kind::Multiline { .. } => pb::UiFieldKind::UI_FIELD_KIND_MULTILINE,
        Kind::List(_) => pb::UiFieldKind::UI_FIELD_KIND_LIST,
        Kind::SecretRef => pb::UiFieldKind::UI_FIELD_KIND_SECRET_REF,
    }
    .into();
    wire.role = match field.role {
        Role::None => pb::UiFieldRole::UI_FIELD_ROLE_UNSPECIFIED,
        Role::Endpoint => pb::UiFieldRole::UI_FIELD_ROLE_ENDPOINT,
        Role::TrustAnchor => pb::UiFieldRole::UI_FIELD_ROLE_TRUST_ANCHOR,
    }
    .into();
    if let Kind::Multiline { syntax } = field.kind {
        wire.syntax = syntax.to_owned();
    }
    match value {
        Value::Text(text) => wire.value = text.clone(),
        Value::Int(number) => wire.value = number.to_string(),
        Value::Bool(value) => wire.value = value.to_string(),
        Value::List(entries) => {
            let attributes = match &field.kind {
                Kind::List(attributes) => attributes.as_slice(),
                _ => &[],
            };
            wire.entries = entries
                .iter()
                .map(|entry| {
                    let filled = |attribute: &Field| entry.get(attribute.name).map(|filled| self::value(attribute, filled));
                    pb::UiEntry { values: attributes.iter().filter_map(filled).collect(), ..Default::default() }
                })
                .collect();
        }
        Value::Other => {}
    }
    wire
}
