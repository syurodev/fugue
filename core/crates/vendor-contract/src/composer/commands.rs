//! The slash menu: what it lists in what order, and why a row cannot be picked.

use crate::observation::SlashCommand;

/// The groups.
pub const COMMAND_GROUP_VENDOR: &str = "vendor";
/// See [`COMMAND_GROUP_VENDOR`].
pub const COMMAND_GROUP_FUGUE: &str = "fugue";
/// The note of a draft with a list.
pub const NOTE_FROM_LAST_SESSION: &str = "from last session";
/// The note of a draft without one.
pub const NOTE_NO_LIST: &str = "Commands load after the first send";

/// One host command.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct FugueCommand {
    pub name: String,
    pub available: bool,
}

/// Where the menu opens.
#[derive(Debug, Clone, Copy, Default)]
#[allow(missing_docs)]
pub struct CommandMenuOptions {
    pub draft: bool,
    pub mid_prompt: bool,
}

/// One row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct CommandRow {
    pub key: String,
    pub group: &'static str,
    pub name: String,
    pub description: String,
    pub disabled: bool,
    pub reason: &'static str,
}

/// One non-empty group.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct CommandMenuGroup {
    pub id: &'static str,
    pub label: &'static str,
    pub rows: Vec<CommandRow>,
}

/// The menu for the typed text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct CommandMenu {
    pub note: &'static str,
    pub groups: Vec<CommandMenuGroup>,
    pub show: bool,
}

/// The name without its slash.
pub fn bare_command_name(name: &str) -> &str {
    name.strip_prefix('/').unwrap_or(name)
}

/// Names that start with the query first, then names that contain it, in the given order.
fn rank<'a, T>(items: &'a [T], name: impl Fn(&T) -> &str, query: &str) -> Vec<&'a T> {
    let needle = query.to_lowercase();
    let lower = |item: &T| bare_command_name(name(item)).to_lowercase();
    let starts = items.iter().filter(|i| lower(i).starts_with(&needle));
    let contains = items.iter().filter(|i| {
        let name = lower(i);
        !name.starts_with(&needle) && name.contains(&needle)
    });
    starts.chain(contains).collect()
}

/// The vendor's group, then the Fugue group. `vendor` is `None` when no list was seen.
pub fn command_menu(vendor: Option<&[SlashCommand]>, fugue: &[FugueCommand], query: &str, options: CommandMenuOptions) -> CommandMenu {
    let Some(vendor) = vendor else {
        return CommandMenu { note: if options.draft { NOTE_NO_LIST } else { "" }, groups: Vec::new(), show: options.draft };
    };
    let vendor_rows: Vec<CommandRow> = rank(vendor, |c| &c.name, query)
        .into_iter()
        .map(|c| {
            let name = bare_command_name(&c.name).to_owned();
            CommandRow {
                key: format!("vendor:{name}"),
                group: COMMAND_GROUP_VENDOR,
                name,
                description: c.description.clone(),
                ..CommandRow::default()
            }
        })
        .collect();
    let fugue_rows: Vec<CommandRow> = rank(fugue, |c| &c.name, query)
        .into_iter()
        .map(|c| {
            let name = bare_command_name(&c.name).to_owned();
            let disabled = options.draft || options.mid_prompt || !c.available;
            let reason = if !disabled {
                ""
            } else if options.draft {
                "Needs a running session"
            } else if options.mid_prompt {
                "Only at the start of the prompt"
            } else {
                "Not available yet"
            };
            CommandRow { key: format!("fugue:{name}"), group: COMMAND_GROUP_FUGUE, name, description: String::new(), disabled, reason }
        })
        .collect();
    let groups: Vec<CommandMenuGroup> = [(COMMAND_GROUP_VENDOR, "Commands", vendor_rows), (COMMAND_GROUP_FUGUE, "Fugue", fugue_rows)]
        .into_iter()
        .filter(|(_, _, rows)| !rows.is_empty())
        .map(|(id, label, rows)| CommandMenuGroup { id, label, rows })
        .collect();
    let show = !groups.is_empty();
    CommandMenu { note: if options.draft { NOTE_FROM_LAST_SESSION } else { "" }, groups, show }
}
