//! Whether a path written in a command leaves the workspace, judged on the text alone: nothing is
//! looked up, so a symlink inside a root is not seen here.

/// The path without empty and `.` elements.
fn clean(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    let joined = parts.join("/");
    match (path.starts_with('/'), joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_owned(),
        (false, false) => joined,
    }
}

fn within_any(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| {
        let root = clean(root);
        path == root || path.strip_prefix(&root).is_some_and(|rest| rest.starts_with('/'))
    })
}

/// Outside: a home reference, any `..` element, or an absolute path under no root.
pub(crate) fn is_outside(path: &str, roots: &[String]) -> bool {
    let path = path.trim();
    if path.is_empty() {
        return false;
    }
    if path.starts_with('~') || path.split(['/', '\\']).any(|part| part == "..") {
        return true;
    }
    let path = clean(path);
    (path.starts_with('/') || path.starts_with('\\')) && !within_any(&path, roots)
}

/// Whether the path passes through a `.git` directory, whose hooks run programs.
pub(crate) fn enters_git(path: &str) -> bool {
    path.split('/').any(|part| part.eq_ignore_ascii_case(".git"))
}
