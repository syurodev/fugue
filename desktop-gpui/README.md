# desktop-gpui

Spike for FUG-379: the Fugue app frame (title bar, left rail, sidebar island, two slot islands) built
natively in Rust with GPUI and GPUI Kit, using static sample data. It is a spike to judge look, feel and
effort. It is not a product decision and does not replace `desktop/`.

![dark](shots/frame-dark.png)
![light](shots/frame-light.png)

The Electron goldens it reproduces are `desktop/e2e/shots/app-frame-dark.png` and `app-frame-light.png`.

## Build and run

```sh
cd desktop-gpui
cargo run              # debug
cargo run --release
```

- Light/dark: `Ctrl+Shift+L` (`Cmd+Shift+L` on macOS). `FUGUE_THEME=dark|light` picks the starting theme;
  without it the system appearance is used.
- Rust 1.100 or newer (tested with 1.100.1).

Linux build notes:

- Needs the system dev packages for xkbcommon, wayland-client, xcb, fontconfig and a Vulkan loader.
- If another `pkg-config` shadows the system one (for example linuxbrew's), build with
  `PKG_CONFIG=/usr/bin/pkg-config cargo build`.
- Keep the machine usable during the first build: `nice -n 10 cargo build -j 6`.
- Headless capture without a GPU: `xvfb-run` plus Mesa lavapipe
  (`VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`) with `WAYLAND_DISPLAY` unset. GPUI's X11 backend only
  draws client-side decorations when a compositor is present, so the screenshots were taken with a stub that
  advertises one; the window itself was rendered by the app, unretouched, then cropped to the frame.

## Direct crates

| Crate | Version | License |
| --- | --- | --- |
| `gpui` (Zed's standalone GPUI) | 0.3.0 | Apache-2.0 |
| `gpui-component` (GPUI Kit, longbridge/gpui-kit) | 1.0.0 | Apache-2.0 |
| `gpui-kit-assets` (Kit icon set, Lucide) | 1.0.0 | Apache-2.0, icons ISC |
| `gpui_platform` (window-system backend: Wayland, X11) | 0.3.0 | Apache-2.0 |

`gpui` and `gpui-component` are the two crates the spike is about. `gpui_platform` is required to start a
GPUI `Application` (the Kit umbrella crate `gpui-kit` normally hides it). `gpui-kit-assets` supplies the
Lucide icons. The Inter font is read from `desktop/src/kit/fonts/` at compile time (SIL OFL), so the two
frames cannot drift apart. Everything else in `Cargo.lock` is transitive.

The lock includes weak-copyleft MPL-2.0 packages (`cbindgen`, `dwrote`, `option-ext`) and no GPL-only packages.

## Layout of the code

| File | Role |
| --- | --- |
| `src/theme.rs` | `tokens.css` mapped onto the Kit `Theme`, plus a `Tokens` global for what the Kit has no slot for |
| `src/title_bar.rs` | Kit `TitleBar`: sidebar toggle, breadcrumb, layout buttons, window controls |
| `src/rail.rs` | Left icon rail with the inbox dot |
| `src/sidebar.rs` | Sidebar island: header, New session, filter, grouped sessions |
| `src/slot.rs` | Slot island: header row and placeholder body |
| `src/sample_data.rs` | Names and states from `sampleData.ts` |
| `src/widgets.rs` | Shared icon button builder |
| `src/main.rs` | Window, theme toggle, frame view |

## Numbers

Measured on Ubuntu GNOME Wayland (real session, GPU), x86_64, Rust 1.100.1, release profile
(`lto = "thin"`, `strip = true`).

| Metric | Value |
| --- | --- |
| Release build, cold (`cargo build --release -j 6`, `nice 10`, 6 jobs) | 7 min 56 s wall, 2647 s CPU, 1.8 GB peak RSS |
| Release rebuild after editing this crate | about 2 min 44 s (thin LTO relinks the whole graph) |
| Binary size (stripped) | 44.3 MiB |
| Idle RAM, 12 s after launch, sum of PSS from `/proc/<pid>/smaps_rollup` | about 111 MiB (3 runs: 113.1, 113.5, 113.7 MB; one process, 31 threads) |

For comparison, Electron's shell measured about 209 MiB PSS with no window open. This frame is static and
tiny, so the number says what GPUI costs at rest, not what a full client will cost.

About 1 MiB of the binary is `AllAssets` (the whole Lucide set). The default `Assets` embeds only the 101
icons the Kit itself draws, and the frame needs 25 others.

## What was hard / what GPUI Kit lacked

What was easy:

- The Kit's `TitleBar` already does client-side decoration on Linux: window move, double click to maximise,
  min/max/close buttons that follow the desktop's button layout, and it hides them when the compositor draws
  its own title bar. `window_border()` adds the resize hit zones. This is a lot of platform work for free.
- `Theme::update` plus `ThemeColor` fields took the `tokens.css` palette without per-element colours; the
  Kit's own `Button`, `Input` and `Tag` pick it up. Light/dark is one call.
- Lucide names in the Kit's icon set match `lucide-react`, so icons mapped one to one.
- It compiled with very few type errors; the flex model is close enough to CSS that the Electron sizes
  transferred directly.

What was hard or missing:

- Documentation. The crates.io package ships no examples, `AGENTS.md` or skills; they only exist on GitHub.
  Several things had to be found by reading source: that `Root` must wrap the view, that icons render blank
  unless an asset source is registered, that `h_flex()` centres its cross axis (a `v_flex()` stretches), and
  that the default asset source has only 101 icons (missing icons are silent, not an error).
- No `secondary-` key alias in key bindings, so cmd versus ctrl needs a `cfg!`. A bad key string panics at
  startup instead of returning an error.
- Content alignment inside a `Button` is not configurable (it is always centred, the knob is crate-private).
  "New session" is left-aligned in Electron, so its content is passed as a full-width child.
- The Kit has no sidebar shell equivalent to the Electron one that matches it; its `Sidebar` is a different
  design. The sidebar, rail and slot islands are plain `div`s with Kit buttons, inputs and tags inside.
- `Tag` padding and font size are not tunable through the API; the badges needed explicit overrides to match
  the 11 px pills.
- Overflow clipping is rectangular, so a child with a background touching a rounded island corner must round
  itself. The frame avoids this by keeping backgrounds off the corners.
- Linux build friction: a shadowing `pkg-config`, a 4 minute debug and 8 minute release first build, a 44 MiB
  binary, and about 8,000 lines of `Cargo.lock` (756 packages).
- Headless capture needs a compositor stand-in, because client-side decorations are off without one.
- Text on lavapipe (software Vulkan) uses subpixel antialiasing, which is visible if you zoom a capture.

Not built (by scope): transcript, composer, approval card, window layouts, drag and drop, real data,
accessibility audit, packaging, CI and tests.

## Where the frame does not match Electron

- Window controls are the Kit's (34 px hit areas, Kit icons), not the Electron 24 px ghost buttons.
- The title bar's controls and the Kit hover states follow the Kit; Electron's tooltips with shortcut hints
  are plain tooltips here.
- The slot header lacks the "Link task" button (out of scope).
- Row heights and pill padding are within a pixel or two of the golden, not pixel-exact.
- The rail includes the API client (Globe) item, which the Electron goldens predate (FUG-351).
- On Linux the window includes a 20 px client-side shadow margin, so a 1520x980 window gives a frame of
  about 1436x896 px.
