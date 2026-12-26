//! The C-08 language rule: most of the long sentences of an entry must be English. Code, quoted
//! text, addresses, paths and identifiers do not count.

use fugue_platform::errcode::Code;

use crate::error::{coded, Failure};
use crate::text;

const MIN_WORDS: usize = 6;
const MAX_NON_ENGLISH: f64 = 0.60;
const MIN_FUNCTION_WORD_RATIO: f64 = 0.12;

const FUNCTION_WORDS: &str = "the a an is are was were be been being have has had do does did will would can could should may might must \
shall to of in for on with at by from as into about through before after between under over and or but if when while where that this these \
those which who what it its they their them we our you your not no only all each every any some such more most other than then so because \
also still just never always there here one two per via without within";

/// Refuses `text` when 60 percent or more of its sentences of six words or more are not English.
pub fn check_language(input: &str) -> Result<(), Failure> {
    let cleaned = strip_non_prose(input);
    let (mut long, mut other) = (0_u32, 0_u32);
    for sentence in text::fields_by(&cleaned, |c| matches!(c, '.' | '!' | '?' | '\n' | ';')) {
        let words: Vec<String> = text::fields_by(sentence, |c| !text::is_letter(c)).map(text::lower).collect();
        if words.len() < MIN_WORDS {
            continue;
        }
        long += 1;
        if !is_english(&words) {
            other += 1;
        }
    }
    if long > 0 && f64::from(other) / f64::from(long) >= MAX_NON_ENGLISH {
        return Err(coded(Code::MemoryLanguage, "memory entry exceeds the non-English prose threshold (C-08)"));
    }
    Ok(())
}

fn is_english(words: &[String]) -> bool {
    let function = words.iter().filter(|word| FUNCTION_WORDS.split_ascii_whitespace().any(|known| known == word.as_str())).count();
    function >= 1 && function as f64 / words.len() as f64 >= MIN_FUNCTION_WORD_RATIO
}

fn strip_non_prose(input: &str) -> String {
    let without_code = strip_delimited(input);
    let mut out = String::with_capacity(without_code.len());
    for token in text::fields_by(&without_code, |c| matches!(c, ' ' | '\t' | '\r')) {
        if !is_technical(token) {
            out.push_str(token);
            out.push(' ');
        }
    }
    out
}

/// Replaces code fences, inline code and quoted strings by a space.
fn strip_delimited(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let fence = |at: usize| chars.get(at..at + 3) == Some(&['`', '`', '`']);
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        if fence(at) {
            at += 3;
            while at < chars.len() && !fence(at) {
                at += 1;
            }
            at += 3;
        } else if c == '`' {
            at += 1;
            while at < chars.len() && chars[at] != '`' {
                at += 1;
            }
            at += 1;
        } else if c == '"' {
            at += 1;
            while let Some(&c) = chars.get(at) {
                if c == '\\' {
                    at += 2;
                    continue;
                }
                at += 1;
                if c == '"' || c == '\n' {
                    break;
                }
            }
        } else {
            out.push(c);
            at += 1;
            continue;
        }
        out.push(' ');
    }
    out
}

fn is_technical(token: &str) -> bool {
    let trimmed = token.trim_matches(|c| ".,!?;:()[]{}<>".contains(c));
    if trimmed.is_empty() {
        return false;
    }
    trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.contains(['/', '\\', '_'])
        || trimmed.contains("::")
        || trimmed.contains("->")
        || trimmed.find('.').is_some_and(|at| at > 0 && at < trimmed.len() - 1)
        || is_camel_case(trimmed)
}

fn is_camel_case(token: &str) -> bool {
    let mut seen_lower = false;
    token.chars().any(|c| {
        if text::is_lower(c) {
            seen_lower = true;
            return false;
        }
        seen_lower && text::is_upper(c)
    })
}
