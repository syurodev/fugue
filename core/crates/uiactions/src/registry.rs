//! The screens, registered by their modules at host start. A module registers whole or not at all.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

use fugue_platform::errcode::{Code, Error};

use crate::action::Action;
use crate::module::UiModule;
use crate::screen::{Field, Kind, Screen};
use crate::text::is_secret_name;
use crate::{
    DEFAULT_FIELD_BYTES, MAX_ATTRIBUTES, MAX_COUNTS, MAX_COUNT_NAME_BYTES, MAX_DRAFT_BYTES, MAX_DRAFT_FIELDS, MAX_MULTILINE_BYTES,
    MAX_TARGET_BYTES,
};

/// An action with its module and its screen.
pub(crate) type FoundAction = (Arc<dyn UiModule>, Arc<Action>, Arc<Screen>);

/// One module, its screens and its actions.
#[derive(Clone)]
pub struct ModuleScreens {
    pub module: &'static str,
    pub screens: Vec<Arc<Screen>>,
    pub actions: Vec<Arc<Action>>,
}

type Registered = (Arc<dyn UiModule>, ModuleScreens);

#[derive(Default)]
pub struct Registry {
    modules: RwLock<BTreeMap<&'static str, Registered>>,
}

impl Registry {
    /// Takes every screen and action of the module, or none when one breaks a rule.
    pub fn register(&self, module: Arc<dyn UiModule>) -> Result<(), Error> {
        let id = module.id();
        if !is_id_part(id) {
            return Err(invalid(format!("the module id {id} is not lower snake case")));
        }
        let mut seen = HashSet::new();
        let mut screens = Vec::new();
        for screen in module.screens() {
            let screen = prepare(id, screen)?;
            if !seen.insert(screen.id) {
                return Err(invalid(format!("the screen {} is declared twice", screen.id)));
            }
            screens.push(Arc::new(screen));
        }
        let mut actions: Vec<Arc<Action>> = Vec::new();
        for action in module.actions() {
            check_action(id, &action, &screens)?;
            if actions.iter().any(|taken| taken.id == action.id) {
                return Err(invalid(format!("the action {} is declared twice", action.id)));
            }
            actions.push(Arc::new(action));
        }
        let mut modules = self.modules.write().unwrap_or_else(PoisonError::into_inner);
        if modules.contains_key(id) {
            return Err(invalid(format!("the module {id} is registered twice")));
        }
        modules.insert(id, (module, ModuleScreens { module: id, screens, actions }));
        Ok(())
    }

    /// Every module with its screens, by module id.
    pub fn modules(&self) -> Vec<ModuleScreens> {
        let modules = self.modules.read().unwrap_or_else(PoisonError::into_inner);
        modules.values().map(|(_, screens)| screens.clone()).collect()
    }

    /// The action with exactly this id, with its module and screen.
    pub(crate) fn action(&self, id: &str) -> Option<FoundAction> {
        let (owner, _) = id.split_once('.')?;
        let modules = self.modules.read().unwrap_or_else(PoisonError::into_inner);
        let (module, registered) = modules.get(owner)?;
        let action = registered.actions.iter().find(|action| action.id == id)?;
        let screen = registered.screens.iter().find(|screen| screen.id == action.screen)?;
        Some((Arc::clone(module), Arc::clone(action), Arc::clone(screen)))
    }

    /// The screen with exactly this id, and its module.
    pub(crate) fn screen(&self, id: &str) -> Option<(Arc<dyn UiModule>, Arc<Screen>)> {
        let (owner, _) = id.split_once('.')?;
        let modules = self.modules.read().unwrap_or_else(PoisonError::into_inner);
        let (module, registered) = modules.get(owner)?;
        let screen = registered.screens.iter().find(|screen| screen.id == id)?;
        Some((Arc::clone(module), Arc::clone(screen)))
    }
}

fn invalid(detail: String) -> Error {
    Error::new(Code::Internal, format!("the screen registration is not valid: {detail}"))
}

fn is_id_part(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_one_line(text: &str) -> bool {
    !text.trim().is_empty() && !text.contains(['\r', '\n'])
}

/// Whether the names are lower snake case and no two are the same.
fn are_ids<'a>(mut names: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    names.all(|name| is_id_part(name) && seen.insert(name))
}

fn check_action(module: &str, action: &Action, screens: &[Arc<Screen>]) -> Result<(), Error> {
    let refuse = |why: &str| Err(invalid(format!("action {}: {why}", action.id)));
    if !action.id.split_once('.').is_some_and(|(owner, name)| owner == module && is_id_part(name)) {
        return refuse("the id must be module.action, of this module");
    }
    if !is_one_line(action.label) {
        return refuse("the label must be one line");
    }
    if !screens.iter().any(|screen| screen.id == action.screen) {
        return refuse("the screen is not one of this module");
    }
    if !are_ids(action.counts.iter().copied()) || !are_ids(action.fields.iter().map(|(name, _)| *name)) {
        return refuse("counts and fields must be lower snake case and differ");
    }
    if action.counts.len() > MAX_COUNTS || action.counts.iter().any(|name| name.len() > MAX_COUNT_NAME_BYTES) {
        return refuse("too many counts, or too long a name");
    }
    Ok(())
}

/// Checks one screen and fills in its defaults.
fn prepare(module: &str, mut screen: Screen) -> Result<Screen, Error> {
    let id = screen.id;
    let refuse = |why: &str| Err(invalid(format!("screen {id}: {why}")));
    if !id.split_once('.').is_some_and(|(owner, name)| owner == module && is_id_part(name)) {
        return refuse("the id must be module.screen, of this module");
    }
    if !is_one_line(screen.title) {
        return refuse("the title must be one line");
    }
    if !are_ids(screen.target.iter().map(|key| key.name)) || !are_ids(screen.views.iter().copied()) {
        return refuse("target keys and views must be lower snake case and differ");
    }
    if screen.target.iter().any(|key| key.max_bytes == 0 || key.max_bytes > MAX_TARGET_BYTES) {
        return refuse("a target key has an invalid max_bytes");
    }
    if screen.fields.len() > MAX_DRAFT_FIELDS {
        return refuse("too many fields");
    }
    // A field the user alone fills is no field of the agent.
    let names = screen.fields.iter().map(|field| field.name).chain(screen.user_only.iter().copied());
    if !are_ids(names) {
        return refuse("fields and user_only names must be lower snake case and differ");
    }
    for field in &mut screen.fields {
        if let Err(why) = prepare_field(field, false) {
            return refuse(&format!("field {}: {why}", field.name));
        }
    }
    Ok(screen)
}

/// The same for a field, and for the attributes of a list.
fn prepare_field(field: &mut Field, in_list: bool) -> Result<(), &'static str> {
    if is_secret_name(field.name) && field.kind != Kind::SecretRef {
        return Err("only a stored secret's name may be in a field named like a secret");
    }
    if !is_one_line(field.label) {
        return Err("the label must be one line");
    }
    let (mut default, mut most) = (DEFAULT_FIELD_BYTES, MAX_DRAFT_BYTES);
    match &mut field.kind {
        Kind::Enum([]) => return Err("an enum needs values"),
        Kind::Int { min, max } if *min > *max => return Err("min is above max"),
        Kind::Multiline { .. } | Kind::List(_) if in_list => return Err("a list holds no list and no multiline"),
        Kind::Multiline { .. } => (default, most) = (MAX_MULTILINE_BYTES, MAX_MULTILINE_BYTES),
        Kind::List(attributes) => {
            default = MAX_DRAFT_BYTES;
            if attributes.is_empty() || attributes.len() > MAX_ATTRIBUTES || !are_ids(attributes.iter().map(|a| a.name)) {
                return Err("a list needs one to eight attributes with names that differ");
            }
            for attribute in attributes {
                prepare_field(attribute, true)?;
            }
        }
        _ => {}
    }
    if field.max_bytes > most {
        return Err("max_bytes is past what a draft holds");
    }
    if field.max_bytes == 0 {
        field.max_bytes = default;
    }
    Ok(())
}
