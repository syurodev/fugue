//! "May this file be attached?", answered before its bytes leave the client, with the limits the
//! send-time check enforces.

use crate::attachment::{
    base64_len, bytes_in, kind_of_media_type, sanitize_attachment_name, AttachmentKind, MAX_ATTACHMENTS, MAX_ATTACHMENT_BYTES,
    MAX_ATTACHMENT_TOTAL_BYTES, MAX_INLINE_TEXT_BYTES,
};
use crate::port::Capability;

/// The refusal when the vendor could not be probed.
pub const ATTACHMENT_UNAVAILABLE: &str = "The vendor could not be checked right now. Try again in a moment.";

/// What a client knows about one file before it reads it.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct AttachmentCandidate {
    pub name: String,
    pub media_type: String,
    pub size: i64,
}

/// The host's reading of one candidate; `error` is empty when it is accepted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct AttachmentVerdict {
    pub name: String,
    pub media_type: String,
    pub kind: AttachmentKind,
    pub error: String,
}

const TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "json", "yaml", "yml", "toml", "xml", "csv", "log", "ts", "tsx", "js", "jsx", "mjs", "cjs", "go", "py", "rs",
    "java", "c", "h", "cpp", "hpp", "sh", "zsh", "bash", "sql", "css", "html", "proto", "graphql", "diff", "patch",
];

const TEXT_ALIASES: &[&str] =
    &["application/json", "application/xml", "application/javascript", "application/typescript", "application/x-yaml", "application/toml"];

/// Lowercased, without parameters; structured-text aliases and untyped text files are text.
pub fn normalize_media_type(file_name: &str, raw: &str) -> String {
    let media = raw.split(';').next().unwrap_or_default().trim().to_lowercase();
    if kind_of_media_type(&media) != AttachmentKind::Unknown {
        return media;
    }
    let extension = || file_name.rsplit('/').next().and_then(|base| base.rsplit_once('.')).map_or("", |(_, ext)| ext).to_lowercase();
    let untyped = media.is_empty() || media == "application/octet-stream";
    if TEXT_ALIASES.contains(&media.as_str()) || (untyped && TEXT_EXTENSIONS.contains(&extension().as_str())) {
        return "text/plain".to_owned();
    }
    media
}

/// A byte count as B, KB or MB.
pub fn format_attachment_size(bytes: i64) -> String {
    if bytes < 1 << 10 {
        format!("{bytes} B")
    } else if bytes < 1 << 20 {
        format!("{} KB", (bytes + 512) >> 10)
    } else {
        format!("{:.1} MB", bytes as f64 / f64::from(1 << 20))
    }
}

fn limit(bytes: usize) -> String {
    format_attachment_size(i64::try_from(bytes).unwrap_or(i64::MAX))
}

fn encoded(size: i64) -> usize {
    base64_len(usize::try_from(size).unwrap_or(0))
}

fn verdict(candidate: &AttachmentCandidate) -> AttachmentVerdict {
    let name = sanitize_attachment_name(&candidate.name);
    let media_type = normalize_media_type(&name, &candidate.media_type);
    let kind = kind_of_media_type(&media_type);
    AttachmentVerdict { name, media_type, kind, error: String::new() }
}

/// The base64 bytes the PDFs of a message of `files` files may take together. The host checks the
/// whole message again when it is sent, with its text.
fn pdf_room(capability: &Capability, files: usize) -> Option<usize> {
    capability.images.map(|limits| limits.files_room(0, files).unwrap_or(0))
}

fn refusal(v: &AttachmentVerdict, size: i64, accepted: usize, total: i64, pdf_total: usize, capability: &Capability) -> String {
    let pdfs = pdf_room(capability, accepted + 1);
    let name = &v.name;
    let over = |bytes: usize| u64::try_from(size).is_ok_and(|s| s > bytes as u64);
    if accepted >= MAX_ATTACHMENTS {
        format!("You can attach at most {MAX_ATTACHMENTS} files per prompt.")
    } else if size <= 0 {
        format!("\"{name}\" is empty.")
    } else if v.kind == AttachmentKind::Unknown {
        format!("\"{name}\" has an unsupported file type.")
    } else if v.kind == AttachmentKind::Image && !capability.image_input {
        "This vendor does not support image attachments.".to_owned()
    } else if v.kind == AttachmentKind::Pdf && !capability.file_input {
        "This vendor does not support PDF attachments.".to_owned()
    } else if v.kind == AttachmentKind::Text && over(MAX_INLINE_TEXT_BYTES) {
        format!("\"{name}\" exceeds the {} text attachment limit.", limit(MAX_INLINE_TEXT_BYTES))
    } else if over(MAX_ATTACHMENT_BYTES) {
        format!("\"{name}\" exceeds the {} file size limit.", limit(MAX_ATTACHMENT_BYTES))
    } else if v.kind == AttachmentKind::Pdf && pdfs.is_some_and(|room| pdf_total.saturating_add(encoded(size)) > room) {
        let most = limit(bytes_in(pdfs.unwrap_or_default()));
        format!("\"{name}\" is too large to send: the PDFs of one message can be at most {most} together.")
    } else if total.saturating_add(size) > MAX_ATTACHMENT_TOTAL_BYTES as i64 {
        format!("Total attachments exceed the {} turn limit.", limit(MAX_ATTACHMENT_TOTAL_BYTES))
    } else {
        String::new()
    }
}

/// Judges the files in order; an accepted one counts against the limits of the later ones.
pub fn check_candidates(files: &[AttachmentCandidate], capability: &Capability) -> Vec<AttachmentVerdict> {
    let (mut accepted, mut total, mut pdf_total) = (0, 0_i64, 0_usize);
    files
        .iter()
        .map(|file| {
            let mut v = verdict(file);
            v.error = refusal(&v, file.size, accepted, total, pdf_total, capability);
            if v.error.is_empty() {
                accepted += 1;
                total = total.saturating_add(file.size);
                if v.kind == AttachmentKind::Pdf {
                    pdf_total = pdf_total.saturating_add(encoded(file.size));
                }
            }
            v
        })
        .collect()
}

/// Refuses every file with [`ATTACHMENT_UNAVAILABLE`].
pub fn unavailable_verdicts(files: &[AttachmentCandidate]) -> Vec<AttachmentVerdict> {
    files.iter().map(|file| AttachmentVerdict { error: ATTACHMENT_UNAVAILABLE.to_owned(), ..verdict(file) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::ImageLimits;

    fn check(files: &[(&str, i64)], images: Option<ImageLimits>) -> Vec<String> {
        let capability = Capability { image_input: true, file_input: true, images, ..Capability::default() };
        let candidate = |&(name, size): &(&str, i64)| {
            let media_type = if name.ends_with(".pdf") { "application/pdf" } else { "image/png" };
            AttachmentCandidate { name: name.to_owned(), media_type: media_type.to_owned(), size }
        };
        check_candidates(&files.iter().map(candidate).collect::<Vec<_>>(), &capability).into_iter().map(|v| v.error).collect()
    }

    #[test]
    fn pdfs_that_cannot_go_in_one_line_are_said_at_attach_time() {
        let limits = Some(ImageLimits { long_edge: 2576, patches: 4784, line_bytes: 8 << 20, region_bytes: 1 << 20, max_side: 8000 });
        let errors = check(&[("a.pdf", 4 << 20), ("b.pdf", 3 << 20), ("c.png", 9 << 20)], limits);
        assert_eq!(errors[0], "");
        assert_eq!(errors[1], "\"b.pdf\" is too large to send: the PDFs of one message can be at most 6.0 MB together.");
        assert_eq!(errors[2], "", "an image over the line is scaled down");
        assert_eq!(check(&[("a.pdf", 7 << 20)], None), [""]);
    }
}
