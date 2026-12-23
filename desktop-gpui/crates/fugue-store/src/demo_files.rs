//! The demo's answer to a file check (FUG-580), in the shape and words of the host, so the chips and a refusal can be
//! seen without one. A Codex session refuses PDFs, so a refusal is there to look at.

use fugue_hostlink::{FileCandidate, FileKind, FileVerdict, VendorKind};

const MAX_FILES: usize = 10;
const MAX_TEXT: u64 = 512 * 1024;
const MAX_FILE: u64 = 20 * 1024 * 1024;
const TEXT_EXTENSIONS: [&str; 8] = ["txt", "md", "json", "yaml", "toml", "rs", "go", "log"];

fn kind_of(file: &FileCandidate) -> (FileKind, String) {
    let text = file.name.rsplit_once('.').is_some_and(|(_, e)| TEXT_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
    match file.media_type.as_str() {
        "application/pdf" => (FileKind::Pdf, file.media_type.clone()),
        image if image.starts_with("image/") => (FileKind::Image, file.media_type.clone()),
        _ if text => (FileKind::Text, "text/plain".to_owned()),
        _ => (FileKind::Other, file.media_type.clone()),
    }
}

pub(crate) fn verdicts(vendor: VendorKind, files: &[FileCandidate]) -> Vec<FileVerdict> {
    let mut accepted = 0;
    files
        .iter()
        .map(|file| {
            let (kind, media_type) = kind_of(file);
            let name = &file.name;
            let error = if accepted >= MAX_FILES {
                format!("You can attach at most {MAX_FILES} files per prompt.")
            } else if file.size == 0 {
                format!("\"{name}\" is empty.")
            } else if kind == FileKind::Other {
                format!("\"{name}\" has an unsupported file type.")
            } else if kind == FileKind::Pdf && vendor == VendorKind::Codex {
                "This vendor does not support PDF attachments.".to_owned()
            } else if kind == FileKind::Text && file.size > MAX_TEXT {
                format!("\"{name}\" exceeds the 512 KB text attachment limit.")
            } else if file.size > MAX_FILE {
                format!("\"{name}\" exceeds the 20.0 MB file size limit.")
            } else {
                accepted += 1;
                String::new()
            };
            FileVerdict { name: name.clone(), media_type, kind, error }
        })
        .collect()
}
