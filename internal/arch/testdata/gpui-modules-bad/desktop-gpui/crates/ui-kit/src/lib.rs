//! Every declaration form, and the look-alikes that declare nothing.

mod plain;
pub(crate) mod folder;
#[cfg(test)]
#[path = "renamed_elsewhere.rs"]
mod renamed;
mod inline {
    mod nested;
}
mod outer;

// mod commented;
/* a /* nested */ comment: mod commented; */
const QUOTED: &str = "mod quoted;";
const RAW: &str = r#"a " quote, then mod quoted;"#;
const BRACE: char = '{';
fn keep<'a>(s: &'a str) -> &'a str {
    s
}
