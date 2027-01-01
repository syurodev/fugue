//! Which schemas show under a connection's filter, as the host matches them. An empty filter shows everything; an
//! entry is a name, `database.name`, or a pattern with `*`.

pub fn is_pattern(entry: &str) -> bool {
    entry.contains('*')
}

/// `*` stands for any run of characters.
fn matches(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(last) = parts.next_back() else { return pattern == text };
    let Some(mut rest) = text.strip_prefix(first) else { return false };
    for part in parts {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

fn covers(entry: &str, name: &str, database: &str) -> bool {
    let qualified = entry.contains('.') && (matches(entry, &format!("{database}.{name}")) || entry == name);
    qualified || matches(entry, name)
}

pub fn shown(filter: &[String], name: &str, database: &str) -> bool {
    filter.is_empty() || filter.iter().any(|entry| covers(entry, name, database))
}

/// Whether a pattern shows this schema: its box cannot turn it off, the pattern has to change.
pub fn held_by_pattern<'a>(filter: &'a [String], name: &str, database: &str) -> Option<&'a str> {
    filter.iter().find(|entry| is_pattern(entry) && covers(entry, name, database)).map(String::as_str)
}

/// The filter after one schema of the unfiltered list `all` is ticked or unticked. It goes back to empty only
/// when every schema shows and no pattern is left, so a hidden schema never comes back by ticking another.
pub fn toggled(filter: &[String], all: &[String], database: &str, name: &str, on: bool) -> Vec<String> {
    let (patterns, named): (Vec<&String>, Vec<&String>) = filter.iter().partition(|entry| is_pattern(entry));
    let mut next: Vec<String> = if filter.is_empty() { all.to_vec() } else { named.into_iter().cloned().collect() };
    let qualified = format!("{database}.{name}");
    if !on {
        next.retain(|entry| entry != name && *entry != qualified);
    } else if !next.iter().any(|entry| entry == name) {
        next.push(name.to_owned());
    }
    let pattern_shows = |schema: &str| patterns.iter().any(|p| covers(p, schema, database));
    if patterns.is_empty() && all.iter().all(|schema| next.contains(schema) || pattern_shows(schema)) {
        return Vec::new();
    }
    next.extend(patterns.into_iter().cloned());
    next
}

#[cfg(test)]
#[path = "schema_filter_tests.rs"]
mod tests;
