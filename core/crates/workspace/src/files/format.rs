//! The byte-level shape of an editable file: the editor works on LF lines without a BOM and
//! without the final newline, and a save puts the three back.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
    /// Both: the buffer keeps every byte as read.
    Mixed,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "lf",
            Self::Crlf => "crlf",
            Self::Mixed => "mixed",
        }
    }
}

/// What a save restores around the editor's buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFormat {
    pub line_ending: LineEnding,
    pub bom: bool,
    pub final_newline: bool,
}

/// One state of a file's bytes. `version` is the SHA-256 of the bytes, empty for a file too large
/// to hash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileStamp {
    pub version: String,
    pub size: u64,
    pub mtime_ns: i64,
}

impl FileStamp {
    pub(crate) fn of(stat: &rustix::fs::Stat) -> Self {
        // The fields differ in type between the platforms.
        #[allow(clippy::unnecessary_cast)]
        let (size, seconds, nanos) = (stat.st_size as u64, stat.st_mtime as i64, stat.st_mtime_nsec as i64);
        Self { version: String::new(), size, mtime_ns: seconds.saturating_mul(1_000_000_000).saturating_add(nanos) }
    }
}

const BOM: char = '\u{feff}';

/// The text of `raw` as the editor's buffer holds it: no BOM, LF line endings (a file with mixed
/// endings keeps them), no final newline.
pub fn editable_text(raw: &str) -> String {
    decode_editable(raw).0
}

pub(crate) fn decode_editable(raw: &str) -> (String, FileFormat) {
    let mut format = FileFormat { line_ending: LineEnding::Lf, bom: false, final_newline: false };
    let text = match raw.strip_prefix(BOM) {
        Some(rest) => {
            format.bom = true;
            rest
        }
        None => raw,
    };
    let crlf = text.matches("\r\n").count();
    let bare = text.matches('\n').count() - crlf;
    if crlf > 0 && bare > 0 {
        format.line_ending = LineEnding::Mixed;
        return (text.to_owned(), format);
    }
    let mut text = match crlf {
        0 => text.to_owned(),
        _ => {
            format.line_ending = LineEnding::Crlf;
            text.replace("\r\n", "\n")
        }
    };
    if text.ends_with('\n') {
        format.final_newline = true;
        text.pop();
    }
    (text, format)
}

pub(crate) fn encode_editable(content: &str, format: FileFormat) -> Vec<u8> {
    let mut out = match format.line_ending {
        LineEnding::Mixed => content.to_owned(),
        ending => {
            let mut text = content.replace("\r\n", "\n");
            if format.final_newline {
                text.push('\n');
            }
            match ending {
                LineEnding::Crlf => text.replace('\n', "\r\n"),
                _ => text,
            }
        }
    };
    if format.bom {
        out.insert(0, BOM);
    }
    out.into_bytes()
}

/// A language name from the file name.
pub fn language_hint(path: &str) -> &'static str {
    let trimmed = path.trim().trim_end_matches('/');
    let name = trimmed.rsplit('/').next().unwrap_or(trimmed).to_lowercase();
    if name == "dockerfile" || name.starts_with("dockerfile.") {
        return "dockerfile";
    }
    if name == "makefile" || name.starts_with("makefile.") {
        return "makefile";
    }
    if matches!(name.as_str(), "go.mod" | "go.sum" | "go.work") {
        return "go";
    }
    match name.rsplit_once('.').map(|(_, extension)| extension) {
        Some("go") => "go",
        Some("ts" | "tsx") => "typescript",
        Some("js" | "jsx") => "javascript",
        Some("py") => "python",
        Some("rs") => "rust",
        Some("rb") => "ruby",
        Some("java") => "java",
        Some("kt") => "kotlin",
        Some("swift") => "swift",
        Some("c" | "h") => "c",
        Some("cpp" | "cc" | "hpp") => "cpp",
        Some("cs") => "csharp",
        Some("php") => "php",
        Some("json") => "json",
        Some("yaml" | "yml") => "yaml",
        Some("toml") => "toml",
        Some("sql") => "sql",
        Some("proto") => "protobuf",
        Some("sh" | "bash" | "zsh") => "bash",
        Some("md" | "mdx") => "markdown",
        Some("css") => "css",
        Some("scss") => "scss",
        Some("html") => "html",
        Some("xml") => "xml",
        Some("lua") => "lua",
        _ => "text",
    }
}
