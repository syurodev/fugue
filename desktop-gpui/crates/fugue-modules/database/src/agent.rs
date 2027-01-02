//! What an agent's draft is to the form of a connection (FUG-520): the values it takes, the draft they make over the
//! one the form holds, and the shape a value is compared in. Pure: nothing is read, drawn or logged here. Every string
//! of a draft is untrusted.

use fugue_store::{AgentField, AgentFieldRole, AgentValue, DbEngine, DbScope, DbSshChoice, DbSslMode};
use icu_normalizer::ComposingNormalizerBorrowed;

use crate::draft::Draft;
use crate::engines::engine;
use crate::fields::{Edit, Field};
use crate::sending::{comment_of, port_of};
use crate::validate::errors;

/// The host's id of the screen.
pub(crate) const SCREEN: &str = "database.connection";

/// What an agent may fill, in the order it is put in: what moves others goes first, so that a value of the draft is
/// not moved after it was set.
pub(crate) const FILLED: [Field; 12] = [
    Field::Engine,
    Field::Host,
    Field::Port,
    Field::User,
    Field::Database,
    Field::SshConfig,
    Field::SslMode,
    Field::CaPath,
    Field::CertPath,
    Field::KeyPath,
    Field::Name,
    Field::Comment,
];

/// The spellings of this machine an agent's draft may leave unencrypted: the host's own list, which is on the strict
/// side of the loopback addresses.
const THIS_MACHINE: [&str; 3] = ["127.0.0.1", "::1", "localhost"];

const SSL_MODES: [(DbSslMode, &str); 4] = [
    (DbSslMode::Disable, "disable"),
    (DbSslMode::Require, "require"),
    (DbSslMode::VerifyCa, "verify-ca"),
    (DbSslMode::VerifyFull, "verify-full"),
];

const ENGINES: [(DbEngine, &str); 2] = [(DbEngine::Postgres, "postgres"), (DbEngine::MySql, "mysql")];

/// A field the form changed because of what was filled.
pub(crate) struct Derived {
    pub field: Field,
    pub label: &'static str,
    pub role: AgentFieldRole,
    pub value: String,
}

/// The draft a fill makes, and what it changed beside the fields it names.
pub(crate) struct Made {
    pub draft: Draft,
    pub derived: Vec<Derived>,
}

/// The field an agent names, when it may fill it.
pub(crate) fn field(name: &str) -> Option<Field> {
    FILLED.into_iter().find(|field| field.name() == name)
}

/// What the field decides of where a stored secret goes, and how the host calls it.
fn deciding(field: Field) -> Option<(AgentFieldRole, &'static str)> {
    let endpoint = |label| Some((AgentFieldRole::Endpoint, label));
    let anchor = |label| Some((AgentFieldRole::TrustAnchor, label));
    match field {
        Field::Engine => endpoint("Engine"),
        Field::Host => endpoint("Host"),
        Field::Port => endpoint("Port"),
        Field::Database => endpoint("Database"),
        Field::User => endpoint("User"),
        Field::SshConfig => endpoint("SSH configuration"),
        Field::SslMode => endpoint("SSL mode"),
        Field::CaPath => anchor("CA certificate"),
        Field::CertPath => anchor("Client certificate"),
        Field::KeyPath => anchor("Client key"),
        _ => None,
    }
}

/// `field` as `draft` holds it, for the fill to list, when it decides where a stored secret goes.
pub(crate) fn derived_of(draft: &Draft, ssh: Option<&[DbSshChoice]>, field: Field) -> Option<Derived> {
    let (role, label) = deciding(field)?;
    Some(Derived { field, label, role, value: value_of(draft, ssh, field)? })
}

pub(crate) fn nfc(text: &str) -> String {
    ComposingNormalizerBorrowed::new_nfc().normalize(text).into_owned()
}

/// The configuration a name stands for: the only visible one of that name. The host normalises both sides (NFC).
fn ssh_id<'a>(choices: &'a [DbSshChoice], name: &str) -> Option<&'a str> {
    let name = nfc(name);
    let mut named = choices.iter().filter(|choice| nfc(&choice.name) == name);
    match (named.next(), named.next()) {
        (Some(choice), None) => Some(&choice.id),
        _ => None,
    }
}

/// The name of a chosen configuration, which no other one has, as a change of tunnel is seen by it. Two of one name are
/// told apart by their scope, and by the id where that is not enough; one that is not listed is its id, as the host
/// says it.
pub(crate) fn ssh_name(choices: &[DbSshChoice], id: &str) -> String {
    let Some(chosen) = choices.iter().find(|choice| choice.id == id) else { return id.to_owned() };
    let name = nfc(&chosen.name);
    if choices.iter().filter(|choice| nfc(&choice.name) == name).count() < 2 {
        return name;
    }
    let scope = if chosen.scope == DbScope::Global { "global" } else { "workspace" };
    let label = format!("{name} ({scope})");
    let taken = |other: &DbSshChoice| {
        let theirs = nfc(&other.name);
        other.id != id && (theirs == label || theirs == name && other.scope == chosen.scope)
    };
    if choices.iter().any(taken) {
        return format!("{name} ({scope}, {id})");
    }
    label
}

/// What `draft` holds in `field`, in the shape it is saved in. `ssh` are the listed configurations, `None` while they
/// are not read: a chosen one then has no name.
pub(crate) fn value_of(draft: &Draft, ssh: Option<&[DbSshChoice]>, field: Field) -> Option<String> {
    let text = |text: &str| Some(text.trim().to_owned());
    let row = engine(draft.engine);
    let (ca, cert, key) = draft.kept_paths();
    let cert_of = |path: &str| Some(if row.client_cert { path.to_owned() } else { String::new() });
    match field {
        Field::Name => text(&draft.name),
        Field::Engine => ENGINES.iter().find(|(id, _)| *id == draft.engine).map(|(_, word)| (*word).to_owned()),
        Field::Host => text(&draft.host),
        Field::User => text(&draft.user),
        Field::Database => text(&draft.database),
        Field::Port => port_of(&draft.port).map(|port| port.to_string()).or_else(|| text(&draft.port)),
        Field::SshConfig if draft.ssh_config_id.is_empty() => Some(String::new()),
        Field::SshConfig => ssh.map(|choices| ssh_name(choices, &draft.ssh_config_id)),
        Field::SslMode => {
            let mode = if row.ssl { draft.ssl_mode } else { DbSslMode::Disable };
            SSL_MODES.iter().find(|(id, _)| *id == mode).map(|(_, word)| (*word).to_owned())
        }
        Field::CaPath => Some(ca.to_owned()),
        Field::CertPath => cert_of(cert),
        Field::KeyPath => cert_of(key),
        Field::Comment => Some(comment_of(&draft.comment)),
        _ => None,
    }
}

/// A value as the form would hold it once saved; `None` where the field takes no such value.
fn as_held(field: Field, sent: &str) -> Option<String> {
    match field {
        Field::Name | Field::Host | Field::User | Field::Database => Some(sent.trim().to_owned()),
        Field::Port => port_of(sent).map(|port| port.to_string()),
        Field::SshConfig => Some(nfc(sent)),
        Field::Comment => Some(comment_of(sent)),
        _ => Some(sent.to_owned()),
    }
}

fn edit_of(field: Field, sent: &str, ssh: Option<&[DbSshChoice]>) -> Option<Edit> {
    let text = sent.to_owned();
    Some(match field {
        Field::Engine => Edit::Engine(ENGINES.iter().find(|(_, word)| *word == sent)?.0),
        Field::Host => Edit::Host(text),
        Field::Port => Edit::Port(text),
        Field::User => Edit::User(text),
        Field::Database => Edit::Database(text),
        Field::SshConfig => Edit::SshConfig(ssh_id(ssh?, sent)?.to_owned()),
        Field::SslMode => Edit::SslMode(SSL_MODES.iter().find(|(_, word)| *word == sent)?.0),
        Field::CaPath => Edit::CaPath(text),
        Field::CertPath => Edit::CertPath(text),
        Field::KeyPath => Edit::KeyPath(text),
        Field::Name => Edit::Name(text),
        Field::Comment => Edit::Comment(text),
        _ => return None,
    })
}

/// SSL is off only for this machine without a tunnel. Only a draft that says where the connection goes, or how, is
/// judged, as the host does: a choice the user saved stays theirs.
fn below_the_floor(draft: &Draft, named: &[Field]) -> bool {
    let placed = named.iter().any(|field| matches!(field, Field::Host | Field::SshConfig | Field::SslMode));
    let here = draft.ssh_config_id.is_empty() && THIS_MACHINE.contains(&draft.host.trim());
    let off = draft.ssl_mode == DbSslMode::Disable || !engine(draft.engine).ssl;
    placed && !here && off
}

/// The draft that `fields` make over `base`, the form as it is set to the saved record or as a new one opens. `None`
/// when the form cannot take them all as they are: then nothing of them is used.
pub(crate) fn fill_over(base: &Draft, fields: &[AgentField], ssh: Option<&[DbSshChoice]>) -> Option<Made> {
    let mut sent: Vec<(Field, &str)> = Vec::with_capacity(fields.len());
    for drafted in fields {
        let field = field(&drafted.name)?;
        let AgentValue::Text(value) = &drafted.value else { return None };
        if sent.iter().any(|(named, _)| *named == field) {
            return None;
        }
        sent.push((field, value));
    }
    sent.sort_by_key(|(field, _)| FILLED.iter().position(|filled| filled == field));
    let edits = sent.iter().map(|(field, value)| edit_of(*field, value, ssh)).collect::<Option<Vec<_>>>()?;
    let mut draft = base.clone();
    draft.moved_by(|draft| edits.into_iter().for_each(|edit| draft.apply(edit)));
    draft.agent_ssl = sent.iter().any(|(named, _)| *named == Field::SslMode).then_some(base.ssl_mode);
    // What the rules of the form made of a value is what was sent, or the draft is not what the agent asked for: a
    // certificate file with SSL off, say.
    let kept = |(field, value): &(Field, &str)| {
        let wanted = as_held(*field, value);
        wanted.is_some() && value_of(&draft, ssh, *field) == wanted
    };
    if !sent.iter().all(kept) {
        return None;
    }
    let named: Vec<Field> = sent.iter().map(|(field, _)| *field).collect();
    // The two files of a client certificate are judged together.
    let pair = |field: Field| matches!(field, Field::CertPath | Field::KeyPath);
    let refused = |wrong: Field| named.contains(&wrong) || pair(wrong) && named.iter().any(|field| pair(*field));
    if errors(&draft, ssh.unwrap_or_default()).iter().any(|(field, _)| refused(*field)) || below_the_floor(&draft, &named) {
        return None;
    }
    let changed = |field: &Field| !named.contains(field) && value_of(base, ssh, *field) != value_of(&draft, ssh, *field);
    let derived = FILLED.into_iter().filter(changed).filter_map(|field| derived_of(&draft, ssh, field));
    Some(Made { derived: derived.collect(), draft })
}

#[cfg(test)]
#[path = "agent_model_tests.rs"]
mod tests;
