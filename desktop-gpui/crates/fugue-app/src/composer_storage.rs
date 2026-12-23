//! Where the composer's drafts and templates are kept (FUG-581): private files in `client/` under the data directory.
//! The demo never installs this, so it neither reads nor writes there.

use std::sync::Arc;

use fugue_native::{default_data_dir, PrivateStore};
use fugue_store::{ComposerLibrary, LibraryFile, LibraryStorage};
use gpui::App;

struct Files(PrivateStore);

impl LibraryStorage for Files {
    fn read(&self, file: LibraryFile) -> Option<Vec<u8>> {
        self.0.read(file.name(), file.max_bytes())
    }

    fn write(&self, file: LibraryFile, bytes: &[u8]) {
        if let Err(err) = self.0.write(file.name(), bytes) {
            // The kind only: never the content.
            eprintln!("could not keep {}: {}", file.name(), err.kind());
        }
    }
}

pub(crate) fn install(cx: &mut App) {
    // With no data directory the app runs without keeping them.
    if let Ok(dir) = default_data_dir() {
        ComposerLibrary::install(Arc::new(Files(PrivateStore::new(dir.join("client")))), cx);
    }
}
