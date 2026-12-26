//! Go's `path.Match`: `*` and `?` never match `/`, `[...]` is a class, `\` escapes.

/// Whether the pattern is well formed.
pub(crate) fn is_valid(pattern: &str) -> bool {
    parse(pattern).is_some()
}

/// Go's `path.Match`; `None` for a malformed pattern.
pub fn matches(pattern: &str, name: &str) -> Option<bool> {
    let tokens = parse(pattern)?;
    let name: Vec<char> = name.chars().collect();
    // The positions of `name` reachable after each token: linear in both, whatever the stars.
    let mut at = vec![false; name.len() + 1];
    at[0] = true;
    for token in &tokens {
        let mut next = vec![false; name.len() + 1];
        if let Token::Star = token {
            // One pass: a star carries every reached position on, up to the next `/`.
            let mut carried = false;
            for i in 0..=name.len() {
                carried = at[i] || (carried && name[i - 1] != '/');
                next[i] = carried;
            }
        } else {
            for i in 0..name.len() {
                next[i + 1] = at[i] && token.accepts(name[i]);
            }
        }
        at = next;
    }
    Some(at[name.len()])
}

enum Token {
    Star,
    Any,
    Char(char),
    Class { negated: bool, ranges: Vec<(char, char)> },
}

impl Token {
    fn accepts(&self, c: char) -> bool {
        match self {
            Self::Star => false,
            Self::Any => c != '/',
            Self::Char(want) => *want == c,
            Self::Class { negated, ranges } => ranges.iter().any(|(low, high)| (*low..=*high).contains(&c)) != *negated,
        }
    }
}

fn parse(pattern: &str) -> Option<Vec<Token>> {
    let mut chars = pattern.chars().peekable();
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        out.push(match c {
            '*' => Token::Star,
            '?' => Token::Any,
            '\\' => Token::Char(chars.next()?),
            '[' => {
                let negated = chars.next_if_eq(&'^').is_some();
                let mut ranges = Vec::new();
                loop {
                    if !ranges.is_empty() && chars.next_if_eq(&']').is_some() {
                        break;
                    }
                    let low = class_char(&mut chars)?;
                    let high = if chars.next_if_eq(&'-').is_some() { class_char(&mut chars)? } else { low };
                    ranges.push((low, high));
                }
                Token::Class { negated, ranges }
            }
            other => Token::Char(other),
        });
    }
    Some(out)
}

fn class_char(chars: &mut impl Iterator<Item = char>) -> Option<char> {
    match chars.next()? {
        '-' | ']' => None,
        '\\' => chars.next(),
        c => Some(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight billion steps when each star walks the name again from every position.
    #[test]
    fn many_stars_cost_one_pass_each() {
        let name = "a".repeat(4000);
        assert_eq!(matches(&format!("a{}", "*".repeat(1000)), &name), Some(true));
        assert_eq!(matches("a*b", &format!("{name}/b")), Some(false));
        assert_eq!(matches("*/*b", "x/yb"), Some(true));
    }
}
