//! The two YAML blocks of an exchange file: the frontmatter and the metadata of an entry.

/// Writes what Go's `go.yaml.in/yaml/v3` writes.
pub(crate) mod emit;
/// Reads untrusted YAML into a small tree.
pub(crate) mod read;
/// Which text YAML would read as something else than text.
mod resolve;
