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
const ESCAPED: char = '\'';
const UNICODE: char = 'é';
const BYTE: u8 = b'{';
const BYTES: &[u8] = b"mod quoted; \" {";
const RAW_BYTES: &[u8] = br##"a "# quote { mod quoted;"##;
mod r#raw_name;
fn keep<'a>(s: &'a str) -> &'a str {
    s
}
