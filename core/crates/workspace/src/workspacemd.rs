//! `WORKSPACE.md`, the document of a workspace that a user and a model read.

use crate::Root;

pub fn workspace_md(id: &str, name: &str, roots: &[Root]) -> String {
    // A name edited into `fugue.toml` must not add lines of its own to what a model reads.
    let name: String = name.chars().map(|c| if c.is_control() || c == '`' { ' ' } else { c }).collect();
    let mut out = format!("# Workspace: {name}\n\n- **ID:** `{id}`\n- **Name:** `{name}`\n\n## Roots\n\n");
    if roots.is_empty() {
        out.push_str("No roots configured.\n");
        return out;
    }
    out.push_str("| Name | Path | Access |\n| --- | --- | --- |\n");
    for root in roots {
        out.push_str(&format!("| {} | `{}` | {} |\n", root.name, root.path, root.access));
    }
    out
}
