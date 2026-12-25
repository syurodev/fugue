mod parity;
mod properties;
mod review;
mod review_two;
mod rules;

use crate::{Options, TagPolicy};

pub(crate) const ROOT: &str = "/workspace/project";

pub(crate) fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

pub(crate) fn with_options<T>(ask: &[&str], allow: &[&str], run: impl FnOnce(&Options<'_>) -> T) -> T {
    let (roots, ask, allow) = (strings(&[ROOT]), strings(ask), strings(allow));
    run(&Options { roots: &roots, shell_ask: &ask, shell_allow: &allow, ..Options::default() })
}

/// The Go registry's built-in tags.
pub(crate) struct Tags;

impl TagPolicy for Tags {
    fn requires_confirmation(&self, tag: &str) -> bool {
        tag != "dev"
    }
}
