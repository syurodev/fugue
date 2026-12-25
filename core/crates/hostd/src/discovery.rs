//! Atomic discovery file `<data_dir>/host.json` matching Go `internal/hostapi/hostjson.go`.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// Discovery file name shared with Go `internal/hostapi/hostjson.go`.
pub const HOST_FILE_NAME: &str = "host.json";
const HOST_FILE_MODE: u32 = 0o600;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Discovery record written atomically for local clients (no secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostFile {
    pub pid: u32,
    pub started_at: String,
    pub socket_path: String,
    pub api_versions: Vec<String>,
    pub host_version: String,
}

/// Returns `<data_dir>/host.json`.
pub fn host_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(HOST_FILE_NAME)
}

/// Atomically writes `host.json` using a `0600` temp file in `data_dir` and rename.
pub fn write_host_file(data_dir: &Path, hf: &HostFile) -> io::Result<()> {
    let payload = serde_json::to_vec(hf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let pid = std::process::id();
    let (tmp_path, mut file) = create_temp_file(data_dir, pid)?;
    if let Err(err) = file.write_all(&payload).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    drop(file);
    if let Err(err) = fs::rename(&tmp_path, host_file_path(data_dir)) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn create_temp_file(data_dir: &Path, pid: u32) -> io::Result<(PathBuf, fs::File)> {
    for _ in 0..64 {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = data_dir.join(format!("{HOST_FILE_NAME}-{pid}-{seq}.tmp"));
        match OpenOptions::new().write(true).create_new(true).mode(HOST_FILE_MODE).open(&tmp_path) {
            Ok(file) => return Ok((tmp_path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "failed to create unique host.json temp file"))
}

/// Removes `<data_dir>/host.json`; an absent file is not an error.
pub fn remove_host_file(data_dir: &Path) -> io::Result<()> {
    match fs::remove_file(host_file_path(data_dir)) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn write_and_remove_host_file_atomically() {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fugue-hostd-disc-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();

        let hf = HostFile {
            pid: 4242,
            started_at: "2023-11-14T22:13:20Z".to_string(),
            socket_path: "/tmp/test/fugue.sock".to_string(),
            api_versions: vec!["v1".to_string()],
            host_version: "0.0.0".to_string(),
        };
        write_host_file(&dir, &hf).unwrap();

        let path = host_file_path(&dir);
        let meta = fs::metadata(&path).unwrap();
        assert_eq!(meta.mode() & 0o777, HOST_FILE_MODE);
        let decoded: HostFile = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(decoded, hf);

        remove_host_file(&dir).unwrap();
        remove_host_file(&dir).unwrap();
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
