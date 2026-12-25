//! The line-based edit of one `section.key`.

/// The position of `target` outside quotes.
fn unquoted(text: &str, target: u8) -> Option<usize> {
    let (mut quote, mut escaped) = (0u8, false);
    for (i, b) in text.bytes().enumerate() {
        if escaped {
            escaped = false;
        } else if quote != 0 {
            if b == b'\\' && quote == b'"' {
                escaped = true;
            } else if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == target {
            return Some(i);
        }
    }
    None
}

/// How many brackets the line opens and does not close.
fn bracket_delta(text: &str) -> i64 {
    let (mut quote, mut escaped, mut delta) = (0u8, false, 0);
    for b in text.bytes() {
        if escaped {
            escaped = false;
        } else if quote != 0 {
            if b == b'\\' && quote == b'"' {
                escaped = true;
            } else if b == quote {
                quote = 0;
            }
        } else {
            match b {
                b'#' => break,
                b'"' | b'\'' => quote = b,
                b'[' | b'{' => delta += 1,
                b']' | b'}' => delta -= 1,
                _ => {}
            }
        }
    }
    delta
}

fn dotted(raw: &str) -> String {
    let parts: Vec<&str> = raw
        .split('.')
        .map(|part| {
            let part = part.trim();
            ['"', '\''].iter().find_map(|q| part.strip_prefix(*q).and_then(|p| p.strip_suffix(*q))).unwrap_or(part)
        })
        .collect();
    parts.join(".")
}

/// The name and whether it is an array of tables.
fn section_header(trimmed: &str) -> Option<(String, bool)> {
    let content = unquoted(trimmed, b'#').map_or(trimmed, |i| &trimmed[..i]).trim();
    if let Some(inner) = content.strip_prefix("[[").and_then(|c| c.strip_suffix("]]")) {
        return Some((dotted(inner), true));
    }
    content.strip_prefix('[').and_then(|c| c.strip_suffix(']')).map(|inner| (dotted(inner), false))
}

fn trailing_comment(line: &str) -> String {
    let Some(at) = unquoted(line, b'#') else {
        return String::new();
    };
    let before = line[..at].trim_end_matches([' ', '\t']).len();
    let space = if before == at { " " } else { &line[before..at] };
    format!("{space}{}", &line[at..])
}

struct Found {
    start: usize,
    end: usize,
    lhs: String,
    comment: String,
}

#[derive(Default)]
struct Layout {
    found: Option<Found>,
    insert_at: Option<usize>,
    first_section: Option<usize>,
}

fn scan(lines: &[String], key: &str, section: &str) -> Layout {
    let mut layout = Layout::default();
    let mut current = String::new();
    let mut array = false;
    let mut in_target = section.is_empty();
    let mut last_content = 0;
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        if let Some((name, is_array)) = section_header(trimmed) {
            layout.first_section.get_or_insert(i);
            if in_target {
                layout.insert_at = Some(last_content);
            }
            (current, array) = (name, is_array);
            in_target = !array && current == section;
            if in_target {
                last_content = i + 1;
            }
            i += 1;
            continue;
        }
        let assign = unquoted(&lines[i], b'=').map(|eq| (lines[i][..eq].trim(), &lines[i][eq + 1..])).filter(|(lhs, _)| !lhs.is_empty());
        let Some((lhs, rhs)) = assign else {
            if in_target {
                last_content = i + 1;
            }
            i += 1;
            continue;
        };
        let (mut depth, mut end) = (bracket_delta(rhs), i);
        while depth > 0 && end + 1 < lines.len() {
            end += 1;
            depth += bracket_delta(&lines[end]);
        }
        if in_target {
            last_content = end + 1;
        }
        let qualified = if current.is_empty() { dotted(lhs) } else { format!("{current}.{}", dotted(lhs)) };
        if !array && qualified == key {
            layout.found = Some(Found { start: i, end, lhs: lhs.to_owned(), comment: trailing_comment(&lines[end]) });
        }
        i = end + 1;
    }
    if in_target && layout.insert_at.is_none() {
        layout.insert_at = Some(last_content);
    }
    layout
}

/// Sets `dotted_key` to `value`, or deletes it.
pub(super) fn apply(lines: &mut Vec<String>, dotted_key: &str, value: Option<&str>) {
    let (section, key) = dotted_key.rsplit_once('.').unwrap_or(("", dotted_key));
    let layout = scan(lines, dotted_key, section);
    if let Some(found) = layout.found {
        let line = value.map(|value| {
            let indent: String = lines[found.start].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            format!("{indent}{} = {value}{}", found.lhs, found.comment)
        });
        lines.splice(found.start..=found.end, line);
        return;
    }
    let Some(value) = value else {
        return;
    };
    let line = format!("{key} = {value}");
    if let Some(at) = layout.insert_at {
        lines.insert(at.min(lines.len()), line);
    } else if section.is_empty() {
        lines.insert(layout.first_section.unwrap_or(lines.len()), line);
    } else {
        if lines.last().is_some_and(|last| !last.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("[{section}]"));
        lines.push(line);
    }
}
