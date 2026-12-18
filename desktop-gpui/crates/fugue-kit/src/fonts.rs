//! The bundled fonts, registered with the text system once at startup.

use std::borrow::Cow;

use gpui::App;

/// Inter and JetBrains Mono ship with the Electron client; the font files are read from there so the two
/// frames cannot drift apart.
pub fn load_fonts(cx: &mut App) {
    let fonts = [
        include_bytes!("../../../../desktop/src/kit/fonts/Inter-Regular.ttf").as_slice(),
        include_bytes!("../../../../desktop/src/kit/fonts/Inter-Medium.ttf").as_slice(),
        include_bytes!("../../../../desktop/src/kit/fonts/Inter-SemiBold.ttf").as_slice(),
        include_bytes!("../../../../desktop/src/kit/fonts/JetBrainsMono-Regular.ttf").as_slice(),
    ];
    // The files are part of the binary, so this fails only if one is corrupt. The text still draws with
    // the system fonts then, so say so and go on instead of aborting the app.
    if let Err(err) = cx.text_system().add_fonts(fonts.into_iter().map(Cow::Borrowed).collect()) {
        eprintln!("could not register the bundled Inter and JetBrains Mono fonts: {err}");
    }
}
