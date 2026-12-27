//! What every window of the app carries (FUG-681): the app id and the icon. A window is opened with [`open`], never with
//! `App::open_window`, so a new one cannot go without them; a test reads the sources of the client to hold that.
//!
//! The id is the name of the Linux package's `.desktop` file: it is what a Wayland shell finds the icon by, and the
//! `WM_CLASS` on X11. The image is for X11 (`_NET_WM_ICON`), which is the only platform GPUI passes it to.

use std::sync::{Arc, OnceLock};

use gpui::{App, Entity, Render, Task, Window, WindowHandle, WindowOptions};
use image::{ImageFormat, RgbaImage};

pub(crate) const APP_ID: &str = "fugue-desktop";

/// From `brand/`, the only source of the logo: the 192 px tile. A Linux package installs `brand/app-icon/linux/` itself.
const ICON_PNG: &[u8] = include_bytes!("../../../../brand/web/icon-192.png");

/// Decoded once. `None` would leave the window without an image; the test below keeps the bytes decodable.
fn icon() -> Option<Arc<RgbaImage>> {
    static ICON: OnceLock<Option<Arc<RgbaImage>>> = OnceLock::new();
    ICON.get_or_init(|| image::load_from_memory_with_format(ICON_PNG, ImageFormat::Png).ok().map(|i| Arc::new(i.into_rgba8()))).clone()
}

fn identified(options: WindowOptions) -> WindowOptions {
    WindowOptions { app_id: Some(APP_ID.to_owned()), icon: icon(), ..options }
}

/// `App::open_window` with the app's id and icon.
pub(crate) fn open<V: 'static + Render>(
    cx: &mut App,
    options: WindowOptions,
    build_root_view: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<gpui::Result<WindowHandle<V>>> {
    cx.open_window(identified(options), build_root_view)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn the_embedded_icon_is_a_192_px_square_decoded_once() {
        let (first, second) = (icon(), icon());
        assert_eq!(first.as_ref().map(|i| i.dimensions()), Some((192, 192)));
        assert!(first.zip(second).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)));
    }

    #[test]
    fn a_window_gets_the_app_id_and_the_icon_and_keeps_its_own_options() {
        let options = identified(WindowOptions { show: false, ..WindowOptions::default() });
        assert_eq!(options.app_id.as_deref(), Some("fugue-desktop"));
        assert!(options.icon.is_some());
        assert!(!options.show);
    }

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                sources(&path, out)?;
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
        Ok(())
    }

    #[test]
    fn no_window_of_the_client_is_opened_around_this_module() -> std::io::Result<()> {
        let mut files = Vec::new();
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."), &mut files)?;
        let mut callers = Vec::new();
        for file in files {
            if std::fs::read_to_string(&file)?.contains(".open_window(") {
                callers.extend(file.file_name().map(|n| n.to_string_lossy().into_owned()));
            }
        }
        assert_eq!(callers, ["window_identity.rs"]);
        Ok(())
    }
}
