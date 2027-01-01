//! Every value of a prefill: names first, then sizes, then each value, then the module's rules.
//! One bad field refuses the whole draft.

use std::collections::HashSet;

use crate::module::{At, Invalid, UiModule};
use crate::ports::{Filled, Ports};
use crate::reply::{refused, refused_field, Code, Refusal};
use crate::rules::{clean, typed};
use crate::screen::{Field, Kind, Screen};
use crate::text::is_secret_name;
use crate::value::{Draft, Entry, Saved, Value};
use crate::{MAX_DRAFT_BYTES, MAX_DRAFT_FIELDS, MAX_ENTRIES, MAX_MULTILINE_BYTES};

/// The draft as the app gets it, in the order of the screen's fields.
pub(crate) async fn checked(
    ports: &dyn Ports,
    module: &dyn UiModule,
    at: At<'_>,
    screen: &Screen,
    draft: &Draft,
    saved: &Saved,
) -> Result<Vec<Filled>, Refusal> {
    if draft.len() > MAX_DRAFT_FIELDS {
        return Err(refused(Code::TooLarge));
    }
    for name in draft.keys() {
        // A field the user alone fills has a registered name, which the refusal may give.
        field_of(&screen.fields, &screen.user_only, name).map_err(|code| {
            let user_only = screen.user_only.iter().find(|only| **only == name.as_str());
            refused_field(code, user_only.copied().unwrap_or_default())
        })?;
    }
    within_size(screen, draft)?;
    let mut cleaned = Draft::new();
    // The stored names already seen: each is looked up once for a draft.
    let mut seen = HashSet::new();
    for field in &screen.fields {
        let Some(raw) = draft.get(field.name) else { continue };
        let value = match &field.kind {
            Kind::List(attributes) => list(ports, at, field, attributes, raw, &mut seen).await?,
            _ => single(ports, at, field, field.name, raw, &mut seen).await?,
        };
        cleaned.insert(field.name.to_string(), value);
    }
    if !cleaned.is_empty() {
        module.check(at, &cleaned, saved).await.map_err(|invalid| match invalid {
            Invalid::Field(name) => refused_field(Code::InvalidValue, name),
            Invalid::Whole => refused(Code::InvalidValue),
            Invalid::Failed(error) => Refusal::Failed(error),
        })?;
    }
    let filled = |field: &Field| cleaned.get(field.name).map(|value| Filled { field: field.clone(), value: value.clone() });
    Ok(screen.fields.iter().filter_map(filled).collect())
}

/// The field of this name, or why an agent may not fill it.
fn field_of<'a>(fields: &'a [Field], user_only: &[&str], name: &str) -> Result<&'a Field, Code> {
    match fields.iter().find(|field| field.name == name) {
        Some(field) if field.kind == Kind::SecretRef => Ok(field),
        // Asked again here, so a registration that slipped through opens no way for a secret.
        _ if is_secret_name(name) => Err(Code::SecretField),
        Some(field) => Ok(field),
        None if user_only.contains(&name) => Err(Code::UserOnlyField),
        None => Err(Code::UnknownField),
    }
}

/// Multiline fields have a room of their own.
fn within_size(screen: &Screen, draft: &Draft) -> Result<(), Refusal> {
    let (mut long, mut rest) = (0, 0);
    for (name, value) in draft {
        let multiline = screen.fields.iter().any(|field| field.name == name.as_str() && matches!(field.kind, Kind::Multiline { .. }));
        match multiline {
            true => long += value.size(),
            false => rest += value.size(),
        }
    }
    match long > MAX_MULTILINE_BYTES || rest > MAX_DRAFT_BYTES {
        true => Err(refused(Code::TooLarge)),
        false => Ok(()),
    }
}

/// One value that is not a list. `shown` is the registered name a refusal gives.
async fn single(
    ports: &dyn Ports,
    at: At<'_>,
    field: &Field,
    shown: &str,
    raw: &Value,
    seen: &mut HashSet<String>,
) -> Result<Value, Refusal> {
    let invalid = || refused_field(Code::InvalidValue, shown);
    let (text, sent) = clean(field, raw).ok_or_else(invalid)?;
    // As sent and as normalised, so that normalisation hides no secret.
    for form in [Some(&text), (sent != text).then_some(&sent)].into_iter().flatten() {
        if ports.holds_secret(form).await.map_err(Refusal::Failed)? {
            return Err(refused_field(Code::SecretField, shown));
        }
    }
    if text.len() > field.max_bytes {
        return Err(refused_field(Code::TooLarge, shown));
    }
    let value = typed(&field.kind, &text).ok_or_else(invalid)?;
    if field.kind == Kind::SecretRef && !seen.contains(&text) {
        if !ports.secret_visible(at.workspace, &text).await.map_err(Refusal::Failed)? {
            return Err(invalid());
        }
        seen.insert(text);
    }
    Ok(value)
}

async fn list(
    ports: &dyn Ports,
    at: At<'_>,
    field: &Field,
    attributes: &[Field],
    raw: &Value,
    seen: &mut HashSet<String>,
) -> Result<Value, Refusal> {
    let Value::List(entries) = raw else { return Err(refused_field(Code::InvalidValue, field.name)) };
    if entries.len() > MAX_ENTRIES {
        return Err(refused_field(Code::TooLarge, field.name));
    }
    let mut cleaned = Vec::with_capacity(entries.len());
    for entry in entries {
        // The refusal names the list: an unknown attribute's name is the agent's own text.
        for name in entry.keys() {
            field_of(attributes, &[], name).map_err(|code| refused_field(code, field.name))?;
        }
        let mut kept = Entry::new();
        for attribute in attributes {
            let Some(raw) = entry.get(attribute.name) else { continue };
            let shown = format!("{}.{}", field.name, attribute.name);
            kept.insert(attribute.name.to_string(), single(ports, at, attribute, &shown, raw, seen).await?);
        }
        cleaned.push(kept);
    }
    let cleaned = Value::List(cleaned);
    if cleaned.size() > field.max_bytes {
        return Err(refused_field(Code::TooLarge, field.name));
    }
    Ok(cleaned)
}
