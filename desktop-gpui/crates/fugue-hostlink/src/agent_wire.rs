//! The arrival check of a request (FUG-514): its size as a whole, the count of its fields and entries, the length of
//! every text and the kinds this client knows. A request that fails is dropped whole: a half filled form misleads. The
//! reason is a fixed sentence, which is all a log line says of it.
//!
//! The caps follow the limits of the layer in the core, with room where the core normalises a value after it counted it.

use std::collections::BTreeMap;

use prost::Message as _;

use super::agent::{AgentAction, AgentEffect, AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentValue};
use super::pb::uiactions as pb;
use super::rows::MAX_ID_BYTES;

/// One event on the wire: the host's own cap.
pub(crate) const MAX_EVENT_BYTES: usize = 1 << 20;
/// A title, a field's label, an action's label, and the session label (40 characters).
const MAX_LABEL_BYTES: usize = 256;
/// A screen, a field, a view, a syntax or an action id.
const MAX_NAME_BYTES: usize = 128;
const MAX_TARGET_KEYS: usize = 32;
/// The values of a target together, and with its keys: what is left always fits the row of `MuteUISession`, which
/// sends a target back.
const MAX_TARGET_BYTES: usize = 2 << 10;
const MAX_TARGET_WIRE_BYTES: usize = 3 << 10;
const MAX_FIELDS: usize = 32;
const MAX_ENTRIES: usize = 100;
const MAX_ATTRIBUTES: usize = 8;
/// A value that is not multiline.
const MAX_VALUE_BYTES: usize = 8 << 10;
/// Those of one draft together.
const MAX_VALUES_BYTES: usize = 16 << 10;
/// The multiline values of one draft together.
const MAX_MULTILINE_BYTES: usize = 64 << 10;
/// What an action tells the agent.
const MAX_TELLS_BYTES: usize = 4 << 10;

type Checked<T> = Result<T, &'static str>;

fn text(value: String, max: usize) -> Checked<String> {
    if value.len() > max {
        return Err("a text is too long");
    }
    Ok(value)
}

/// A text that must be there.
fn id(value: String, max: usize) -> Checked<String> {
    if value.is_empty() {
        return Err("an id is missing");
    }
    text(value, max)
}

/// What is left of the draft's room for values.
struct Room {
    plain: usize,
    long: usize,
}

impl Room {
    fn take(&mut self, kind: AgentFieldKind, bytes: usize) -> Checked<()> {
        let (left, each) = match kind {
            AgentFieldKind::Multiline => (&mut self.long, MAX_MULTILINE_BYTES),
            _ => (&mut self.plain, MAX_VALUE_BYTES),
        };
        if bytes > each {
            return Err("a value is too long");
        }
        *left = left.checked_sub(bytes).ok_or("the values are too long together")?;
        Ok(())
    }
}

fn kind_of(value: i32) -> Checked<AgentFieldKind> {
    use pb::UiFieldKind as K;
    Ok(match K::try_from(value).map_err(|_| "an unknown kind of field")? {
        K::Unspecified => return Err("a field with no kind"),
        K::Text => AgentFieldKind::Text,
        K::HostName => AgentFieldKind::HostName,
        K::Int => AgentFieldKind::Int,
        K::Enum => AgentFieldKind::Enum,
        K::Bool => AgentFieldKind::Bool,
        K::Path => AgentFieldKind::Path,
        K::Ref => AgentFieldKind::Ref,
        K::Multiline => AgentFieldKind::Multiline,
        K::List => AgentFieldKind::List,
        K::SecretRef => AgentFieldKind::SecretRef,
    })
}

fn role_of(value: i32) -> Checked<AgentFieldRole> {
    use pb::UiFieldRole as R;
    Ok(match R::try_from(value).map_err(|_| "an unknown role of field")? {
        R::Unspecified => AgentFieldRole::None,
        R::Endpoint => AgentFieldRole::Endpoint,
        R::TrustAnchor => AgentFieldRole::TrustAnchor,
    })
}

/// One field; `nested` for an attribute of a list's entry, which is neither a list nor long text.
fn field(wire: pb::UiValue, room: &mut Room, nested: bool) -> Checked<AgentField> {
    let kind = kind_of(wire.kind)?;
    let role = role_of(wire.role)?;
    if nested && matches!(kind, AgentFieldKind::List | AgentFieldKind::Multiline) {
        return Err("a list or long text inside a list");
    }
    let value = if kind == AgentFieldKind::List {
        if !wire.value.is_empty() || wire.entries.len() > MAX_ENTRIES {
            return Err("a list that is not one");
        }
        let entry = |entry: pb::UiEntry, room: &mut Room| {
            if entry.values.len() > MAX_ATTRIBUTES {
                return Err("too many attributes");
            }
            entry.values.into_iter().map(|value| field(value, room, true)).collect::<Checked<Vec<_>>>()
        };
        AgentValue::List(wire.entries.into_iter().map(|each| entry(each, room)).collect::<Checked<_>>()?)
    } else {
        if !wire.entries.is_empty() {
            return Err("entries on a field that is no list");
        }
        room.take(kind, wire.value.len())?;
        AgentValue::Text(wire.value)
    };
    Ok(AgentField {
        name: id(wire.name, MAX_NAME_BYTES)?,
        label: text(wire.label, MAX_LABEL_BYTES)?,
        kind,
        role,
        syntax: text(wire.syntax, MAX_NAME_BYTES)?,
        value,
    })
}

fn action(wire: pb::UiAction) -> Checked<AgentAction> {
    use pb::UiEffect as E;
    let effect = match E::try_from(wire.effect).map_err(|_| "an unknown effect")? {
        E::Unspecified => return Err("an action with no effect"),
        E::Read => AgentEffect::Read,
        E::Change => AgentEffect::Change,
    };
    Ok(AgentAction {
        id: id(wire.id, MAX_NAME_BYTES)?,
        label: text(wire.label, MAX_LABEL_BYTES)?,
        effect,
        tells: text(wire.tells, MAX_TELLS_BYTES)?,
        tells_when_edited: text(wire.tells_when_edited, MAX_TELLS_BYTES)?,
    })
}

fn target(wire: impl IntoIterator<Item = (String, String)>) -> Checked<BTreeMap<String, String>> {
    let mut held = BTreeMap::new();
    let (mut values, mut keys) = (0, 0);
    for (key, value) in wire {
        values += value.len();
        keys += key.len();
        if held.len() == MAX_TARGET_KEYS || values > MAX_TARGET_BYTES || values + keys > MAX_TARGET_WIRE_BYTES {
            return Err("a target too large");
        }
        held.insert(id(key, MAX_NAME_BYTES)?, value);
    }
    Ok(held)
}

/// The request `event` carries, for the workspace it was asked for.
pub(crate) fn check(event: pb::UiEvent, workspace_id: &str) -> Checked<AgentRequest> {
    if event.encoded_len() > MAX_EVENT_BYTES {
        return Err("the event is too large");
    }
    let load = match pb::UiLoad::try_from(event.load).map_err(|_| "an unknown load")? {
        pb::UiLoad::Unspecified => return Err("no load"),
        pb::UiLoad::Auto => AgentLoad::Auto,
        pb::UiLoad::OnClick => AgentLoad::OnClick,
    };
    let at = event.expires_at.ok_or("no expiry")?;
    let expires_at_ms = at.seconds.saturating_mul(1000).saturating_add(i64::from(at.nanos) / 1_000_000);
    if event.draft.len() > MAX_FIELDS {
        return Err("too many fields");
    }
    // The host counts the long values before it normalises them, and normalising can double one (U+0958).
    let mut room = Room { plain: MAX_VALUES_BYTES, long: 2 * MAX_MULTILINE_BYTES };
    let draft = event.draft.into_iter().map(|value| field(value, &mut room, false)).collect::<Checked<Vec<_>>>()?;
    let view = text(event.view, MAX_NAME_BYTES)?;
    let result_id = text(event.result_id, MAX_ID_BYTES)?;
    Ok(AgentRequest {
        request_id: id(event.request_id, MAX_ID_BYTES)?,
        workspace_id: id(workspace_id.to_owned(), MAX_ID_BYTES)?,
        session_id: id(event.session_id, MAX_ID_BYTES)?,
        session_label: text(event.session_label, MAX_LABEL_BYTES)?,
        screen: id(event.screen, MAX_NAME_BYTES)?,
        title: text(event.title, MAX_LABEL_BYTES)?,
        target: target(event.target)?,
        view: (!view.is_empty()).then_some(view),
        load,
        opened_by_session: event.opened_by_session,
        expires_at_ms,
        draft,
        action: event.action.map(action).transpose()?,
        result_id: (!result_id.is_empty()).then_some(result_id),
        vault: (text(event.vault_incarnation, MAX_ID_BYTES)?, event.vault_revision),
    })
}

#[cfg(test)]
#[path = "agent_wire_tests.rs"]
mod tests;
