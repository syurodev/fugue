//! The demo host's answers to the caret menus (FUG-579): a made-up command list in the host's shape, a few folders and a
//! file search. The words are made up here.

use fugue_hostlink::{CommandGroup, CommandMenu, CommandQuery, CommandRow, DirItem, Found, FoundPath, MenuAnswer, MenuRead};

const VENDOR: [(&str, &str); 7] = [
    ("compact", "Summarize the conversation so far and keep going with less context"),
    ("clear", "Start over with an empty context"),
    ("context", "Show what fills the context window"),
    ("cost", "Show the cost and length of this session"),
    ("init", "Write a project guide for the agent"),
    ("review", "Review the pending changes"),
    ("security-review", "Look for security problems in the pending changes"),
];
const FUGUE: [(&str, bool); 3] = [("fugue:handoff", true), ("fugue:delegate", true), ("fugue:team", false)];

const TREE: [(&str, &[(&str, bool)]); 4] = [
    ("", &[("crates", true), ("shots", true), ("target", true), ("Cargo.toml", false), ("README.md", false), ("clippy.toml", false)]),
    ("crates", &[("fugue-app", true), ("fugue-hostlink", true), ("fugue-modules", true), ("fugue-store", true), ("ui-kit", true)]),
    ("crates/ui-kit", &[("src", true), ("Cargo.toml", false)]),
    ("crates/ui-kit/src", &[("chips.rs", false), ("controls.rs", false), ("morph.rs", false), ("reveal.rs", false), ("theme.rs", false)]),
];

const FILES: [&str; 9] = [
    "crates/fugue-app/src/main.rs",
    "crates/fugue-app/src/main_windows.rs",
    "crates/fugue-modules/session/src/composer.rs",
    "crates/fugue-modules/session/src/composer_row.rs",
    "crates/fugue-store/src/composer_model.rs",
    "crates/ui-kit/src/controls.rs",
    "crates/ui-kit/src/morph.rs",
    "crates/ui-kit/src/theme.rs",
    "crates/ui-kit/src/motion.rs",
];

fn matching(name: &str, query: &str) -> Option<u8> {
    let (name, query) = (name.to_lowercase(), query.to_lowercase());
    if name.starts_with(&query) {
        Some(0)
    } else {
        name.contains(&query).then_some(1)
    }
}

fn command_menu(q: &CommandQuery) -> CommandMenu {
    let draft = q.session_id.is_empty();
    let row = |id: &str, name: &str, description: &str, reason: &str| CommandRow {
        key: format!("{id}:{name}"),
        name: name.into(),
        description: description.into(),
        disabled: !reason.is_empty(),
        reason: reason.into(),
    };
    let mut vendor: Vec<_> = VENDOR.iter().filter_map(|c| matching(c.0, &q.query).map(|t| (t, c))).collect();
    vendor.sort_by_key(|c| c.0);
    let reason = |available: bool| match () {
        () if draft => "Needs a running session",
        () if q.mid_prompt => "Only at the start of the prompt",
        () if !available => "Not available yet",
        () => "",
    };
    let fugue: Vec<_> = FUGUE.iter().filter(|c| matching(c.0, &q.query).is_some()).collect();
    let groups = [
        ("Commands", vendor.iter().map(|(_, c)| row("vendor", c.0, c.1, "")).collect::<Vec<_>>()),
        ("Fugue", fugue.iter().map(|c| row("fugue", c.0, "", reason(c.1))).collect()),
    ]
    .into_iter()
    .filter(|(_, rows)| !rows.is_empty())
    .map(|(label, rows)| CommandGroup { label: label.into(), rows })
    .collect::<Vec<_>>();
    let show = !groups.is_empty();
    CommandMenu { note: if draft { "from last session".into() } else { String::new() }, groups, show }
}

pub(crate) fn answer(read: &MenuRead) -> Result<MenuAnswer, ()> {
    match read {
        MenuRead::Commands(q) => Ok(MenuAnswer::Commands(command_menu(q))),
        MenuRead::Dir { path, .. } => {
            let (_, entries) = TREE.iter().find(|(dir, _)| dir == path).ok_or(())?;
            let item = |(name, is_dir): &(&str, bool)| DirItem { name: (*name).into(), is_dir: *is_dir, ignored: *name == "target" };
            Ok(MenuAnswer::Dir(entries.iter().map(item).collect()))
        }
        MenuRead::Find { query, .. } => {
            let mut files: Vec<_> = FILES.iter().filter_map(|path| matching(path.rsplit('/').next()?, query).map(|t| (t, path))).collect();
            files.sort_by_key(|f| f.0);
            let files = files.into_iter().map(|(_, path)| FoundPath { root_name: "desktop-gpui".into(), path: (*path).into() }).collect();
            Ok(MenuAnswer::Found(Found { files, truncated: false }))
        }
        // The demo has no disk.
        MenuRead::Named { root_name, name, .. } => {
            let found = crate::demo_names::found(name).into_iter();
            let files = found.map(|path| FoundPath { root_name: root_name.clone(), path }).collect();
            Ok(MenuAnswer::Found(Found { files, truncated: false }))
        }
    }
}
