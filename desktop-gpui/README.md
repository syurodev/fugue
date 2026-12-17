# desktop-gpui

Spikes for FUG-379, FUG-380 and FUG-383: the Fugue app frame (title bar, left rail, sidebar island, slot
islands) built natively in Rust with GPUI and GPUI Kit. FUG-380 added a 10,000-item streaming transcript and a
composer (synthetic data, still available with `FUGUE_DEMO=1`). FUG-383 connects the app to a real
`fugue serve` through the Host API, read-only. It is a spike to judge look, feel, effort and speed. It is not a
product decision and does not replace `desktop/`.

FUG-383 (connected to a scratch host; sessions grouped by workspace, transcript with live items):

![connected, dark](shots/hostlink-connected-dark.png)
![connected, light](shots/hostlink-connected-light.png)
![host not running](shots/hostlink-not-running-dark.png)
![untrusted host](shots/hostlink-untrusted-dark.png)

![dark](shots/frame-dark.png)
![light](shots/frame-light.png)

FUG-380 (transcript and composer):

![transcript light](shots/transcript-light.png)
![transcript dark](shots/transcript-dark.png)
![transcript, mid-stream](shots/transcript-streaming.png)

The Electron goldens it reproduces are `desktop/e2e/shots/app-frame-dark.png` and `app-frame-light.png`.

## Build and run

```sh
cd desktop-gpui
cargo run              # debug
cargo run --release
```

- With no switch the app looks for a host (see "Host API connection"). `FUGUE_DEMO=1` keeps the FUG-380
  synthetic data and does not connect at all.
- Environment switches, all booleans: `1/true/yes/on` or `0/false/no/off`, case-insensitive. Unset uses the
  default; an unknown value uses the default after one warning on stderr.
  - `FUGUE_DEMO` (default off): `1` shows the synthetic transcript and never opens the host socket. The
    three switches below only act in demo mode.
  - `FUGUE_STREAM` (default on): `0` stops streaming.
  - `FUGUE_AUTOSCROLL` (default off): `1` sweeps the list instead of following the tail.
  - `FUGUE_STREAM_CAP` (default off): `1` drops the oldest item per arrival so a long run holds 10,000 items.
    Without it the default run grows without bound, about 1,200 items per minute.
  - `FUGUE_PERF` (default off): `1` logs time to first paint and frame intervals to stderr.
  - `measure.sh idle|stream|scroll` drives them and reads `/proc` (see Measurements).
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
Lucide icons. Inter and JetBrains Mono are read from `desktop/src/kit/fonts/` at compile time (SIL OFL; JetBrains Mono's
licence is `desktop/src/kit/fonts/JetBrainsMono-OFL.txt`), so the two frames cannot drift apart. Everything
else in `Cargo.lock` is transitive.

The lock includes weak-copyleft MPL-2.0 packages (`cbindgen`, `dwrote`, `option-ext`) and no GPL-only packages.
It has 765 packages. Eight of them are tree-sitter crates: they are MIT, they compile C through `cc`, and
`tree-sitter-json` comes in through the Kit's `tree-sitter` feature (the five grammars above are ours).

## Layout of the code

| File | Role |
| --- | --- |
| `src/theme.rs` | `tokens.css` mapped onto the Kit `Theme`, plus a `Tokens` global for what the Kit has no slot for |
| `src/title_bar.rs` | Kit `TitleBar`: sidebar toggle, breadcrumb, layout buttons, window controls |
| `src/rail.rs` | Left icon rail with the inbox dot |
| `src/sidebar.rs` | Sidebar island: header, New session, filter, grouped sessions |
| `src/slot.rs` | Slot island: header row and body (placeholder unless one is given) |
| `src/transcript/model.rs`, `generator.rs` | Item shapes; seeded generator (same seed, same 10,000 items) |
| `src/transcript/view.rs`, `stream.rs` | Kit `MessageScroller` host; streaming, auto-scroll and cap timers |
| `src/transcript/row*.rs` | Row renderers: user bubble, Markdown and code, tool row, diff |
| `src/transcript/links.rs` | Link and image policy of the Markdown row (see "Link policy") |
| `src/composer.rs` | Floating composer: Kit multi-line input, Enter sends, Shift+Enter adds a line |
| `src/perf.rs` | `FUGUE_PERF=1` first-paint, frame-interval and stall logging |
| `measure.sh` | Runs the app and reads PSS and CPU from `/proc` |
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

The 111 MiB above is the FUG-379 frame alone (12 s after launch, earlier build). The transcript idle figure in
Measurements is about 90 MiB (15 s after launch, this build). They differ and the reason is not known: timing
and build differ, but I did not measure which one accounts for the gap.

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
  binary, and about 8,000 lines of `Cargo.lock` (765 packages).
- Headless capture needs a compositor stand-in, because client-side decorations are off without one.
- Text on lavapipe (software Vulkan) uses subpixel antialiasing, which is visible if you zoom a capture.

Not built (by scope): approval card, window layouts, drag and drop, accessibility audit, packaging, CI and
tests. Real data arrived in FUG-383 (read-only, below).

## Where the frame does not match Electron

- Window controls are the Kit's (34 px hit areas, Kit icons), not the Electron 24 px ghost buttons.
- The title bar's controls and the Kit hover states follow the Kit; Electron's tooltips with shortcut hints
  are plain tooltips here.
- The slot header lacks the "Link task" button (out of scope).
- Row heights and pill padding are within a pixel or two of the golden, not pixel-exact.
- The rail includes the API client (Globe) item, which the Electron goldens predate (FUG-351).
- On Linux the window includes a 20 px client-side shadow margin, so a 1520x980 window gives a frame of
  about 1436x896 px.

# FUG-380: streaming transcript and Vietnamese composer

## What it does

The main slot shows 10,000 synthetic items (fixed seed `0xF06E2026`): user bubbles, assistant Markdown
(paragraphs, inline code, links, lists, a table now and then, Vietnamese sentences), fenced code with
tree-sitter highlighting (rust, go, typescript, bash, python), tool rows (collapsed, click to expand) and
small unified diffs. With streaming on, about 20 items arrive per second and the newest assistant reply
grows about 60 tokens per second. The view follows the tail until the user scrolls up, then shows the Kit's
jump-to-latest button. The composer floats at the bottom: Enter sends, Shift+Enter adds a line, and a sent
message appends a user item and follows the tail.

## Kit components used, and what is by hand

Used from the Kit as is:

- `MessageScroller` / `MessageScrollerState` (`gpui_component::message_scroller`): variable-height virtual
  list, tail following, scrollbar, jump-to-latest button, bottom fade. This is the part that makes the
  spike cheap; it exists in 1.0.0 but is not in the crates.io docs.
- `TextView::markdown`: Markdown parse on a background task, cached per element id, incremental append for
  streamed text, tables, lists, inline code, links and tree-sitter code highlighting (the grammars are Cargo
  features of `gpui-component`: `tree-sitter-{bash,go,python,rust,typescript}`).
- `Textarea` + `TextareaState` (`auto_grow(1, 8)`, `submit_on_enter(true)`): the multi-line input.
- `Button`, `Icon`, `Theme`, the FUG-379 theme.

Built by hand: the item model and generator, the row layouts (user bubble, tool row, diff block, column
width and spacing), the stream timers, the auto-scroll, the composer card and its pinning over the list,
and the perf probe. The diff block is plain `div`s on purpose: eight lines of tinted rows do not need the
Kit's `diff` module, which is a full diff viewer.

The Kit's Markdown was not too heavy for 10,000 rows: only the rows in view (plus a 400 px overdraw) create
a `TextView`, and its state is keyed by item id. Nothing is cached for rows scrolled away; they re-parse
on return, on a background task, and the row height can change a frame later.

## Measurements

Machine: the owner's Ubuntu GNOME Wayland session with GPU, release build, window 1520x980, 10,000 items.
All numbers below come from that real Wayland session (not Xvfb, not lavapipe), via `measure.sh`.
The window must stay visible: GNOME stops frame callbacks for a covered window. `perf.rs` treats every gap over
one second as a stall: it counts them, sums them, and keeps them out of the percentiles. Each 5 s report
and the final line print `stalls`, `stalled_s` and `longest_stall_ms`; a thread also prints `open_gap_ms`
each second while a gap is still open.

| Metric (Electron budget, desktop-shell section 7) | Result | Budget |
| --- | --- | --- |
| Time from `main` to the first paint call (excludes exec and dynamic loading; Markdown rows may still be parsing), 10,000 items (9 launches) | 184 to 279 ms, median about 230 ms | <= 500 ms |
| Total PSS, idle, 10,000 items, 15 s after launch | 90.0 MiB | n/a |
| Total PSS, streaming 5 min with the item count held at 10,000 (`FUGUE_STREAM_CAP=1`) | 100.1 MiB at 15 s, 97.6 MiB at 5 min 15 s | flat |
| Frame interval, streaming, whole 5 min (15,104 painted frames after a 5 s warm-up; 5 min at 60 fps would be about 18,500) | p50 16.7 ms, p95 17.6 ms, longest 635.6 ms, excluding gaps over 1 s | 60 fps |
| Stalls (gaps over 1 s), same 5 min run | 3 stalls listed by the old probe, longest 8.6 s; the other roughly 55 s without frames were not counted, so the total stalled time is not known | 0 |
| Re-run, streaming 2 min, `FUGUE_STREAM_CAP=1`, new probe (window visibility not guaranteed, see below) | about 2,340 frames; after warm-up p50 16.9 ms, p95 41.0 ms, longest 405 ms excluding stalls; 6 stalls, 79.7 s stalled, longest 57.8 s | 60 fps |
| Frame interval, fast auto-scroll, 60 s (3,285 frames) | p50 16.7 ms, p95 18.9 ms, longest 34.0 ms | 60 fps |
| CPU, idle, 30 s | 0.03% of one core | <= 1% |
| CPU while streaming / while auto-scrolling (for headroom) | 20.4% / 31.8% of one core | n/a |

Notes on reading these:

- A frame interval is the time between two painted frames, so it is vsync-capped intervals between painted
  frames, excluding gaps over 1 s, which are reported separately as stalls. It does not show how much
  headroom a frame has; the CPU rows are the headroom.
- The 5-minute run's frame count (15,104) is about 3,400 below 60 fps over 315 s. The old probe kept only the
  three stalls it saw, which add up to at most about 26 s, so about 55 s without frames went unreported. The
  probe now counts every gap.
- The 635.6 ms longest streaming interval is one frame in the real session and is unexplained.
- Stalls still happen. In the 2-minute re-run the app painted at 60 fps for about 25 s, then ran at about
  25 fps (p50 about 40 ms) and then stopped getting frames for 3 to 58 s at a time (6 stalls, 79.7 s of 125 s).
  Another run the same hour had no stalls but ran at about 25 fps throughout. I could not bring the window to
  the front or confirm it was uncovered while the IDE, a VM and other apps were running on the machine, so I
  cannot say the window was visible. The pattern (frame callbacks throttled and then withheld) matches GNOME
  not scheduling a covered window, but the logs do not show the cause, so it is unexplained. A clean
  visible-window run is still owed.
- The streaming run was repeated with the cap on so item count is constant: that is what makes the PSS a
  leak test. The default run (no cap) grows without bound, about 1,200 items per minute; `FUGUE_STREAM_CAP=1`
  holds it at 10,000.
- An earlier idle run showed 1.13% CPU because the mouse was over the window; with the window left alone the
  process makes no frames and uses 0 ticks in 40 s.
- Auto-scroll sweeps rows 1,500 to 8,500 at one row per 16 ms (about 60 rows, roughly 6,000 px, per second), so it is a fast
  scroll through unmeasured rows, not a trackpad replay.
- Not measured: scrolling with a real wheel or trackpad, resize while streaming, a second window, a
  Vulkan-less machine.

## Vietnamese IME

I cannot drive a real IME on GNOME Wayland, so no IME result is claimed. What the source says (gpui 0.3.0,
`gpui-base` 1.0.0, `gpui_platform_linux` 0.3.0):

- The Kit input is wired to the platform IME path. `InputBaseState` implements `EntityInputHandler`
  (`marked_text_range`, `replace_and_mark_text_in_range`, `bounds_for_range`, `unmark_text`, ...), and the
  input element calls `window.handle_input(&focus_handle, ElementInputHandler::new(bounds, state), cx)` on
  every paint (`gpui-base/src/input/base/element.rs`). The `Textarea` the composer uses is this same engine.
- On Wayland the backend binds `zwp_text_input_manager_v3` (text-input-v3). On a text-input `Enter` it
  enables IME, and on `Leave` it disables it. It handles `PreeditString` (stores the preedit and cursor
  range), `CommitString` and `Done` (which calls `handle_ime(SetMarkedText ...)` or `DeleteText`)
  (`gpui_platform_linux/src/linux/wayland/client.rs`).
- The candidate window position: the input records its caret rectangle (`ime_anchor`), GPUI reports it
  through `set_ime_cursor_rectangle` plus a `commit`, and re-sends it after each `Done`. So the popup should
  follow the caret; this is the item to check by eye.
- The input draws the marked (preedit) text underlined (`split_run_for_ime_underline`) and keeps the
  original text so a cancelled composition can be restored.
- X11 (XWayland or an X session) goes through XIM (`xim` crate), a different path that is not covered by the
  checklist below.

Two things in the source worth knowing when testing:

- A `CommitString` of exactly one byte is delivered as a key press, not as text (a workaround for IBus
  grabbing letters in vim mode). A Telex commit of a single ASCII letter therefore arrives as a normal key.
- The content type is always `ContentPurpose::Normal`; there is no per-field purpose, so password-style
  hints are not sent.

### Owner checklist (GNOME Wayland, click into the composer first)

Fill the last two columns by hand: `ibus-bamboo` (Telex) and `fcitx5-unikey` or `fcitx5-bamboo` (Telex).

| Case | Expected | IBus bamboo | Fcitx5 |
| --- | --- | --- | --- |
| Type `Tieesng Vieejt cos daaus` | "Tiếng Việt có dấu", no letters lost or doubled | | |
| Type `nguwowif` | "người" | | |
| Type `dduwowcj` | "được" | | |
| Type `uwowcs` | "ước" | | |
| Backspace while composing | removes the last composed key, the underline stays on the rest | | |
| Mouse click elsewhere in the text while composing | the composition is committed, the caret moves to the click | | |
| Move the cursor (arrow keys) inside composed text | composition commits, caret moves, no duplicated text | | |
| Paste Vietnamese text (Ctrl+V) | pasted as is, no stray preedit | | |
| Candidate / preedit popup position | next to the caret, follows it on new lines and when the composer grows | | |
| Enter while composing | commits the preedit, does not send | | |
| Enter after composing | sends; Shift+Enter adds a line | | |

## What was hard or missing

- The Kit makes this spike cheap, but only if you find `MessageScroller`; neither the crates.io page nor the
  README mention it.
- Row height while Markdown parses: a row's `TextView` parses on a background task, so a row can show at
  one height and settle at another a frame later; the Kit's list absorbs it, but fast scrolling through
  unmeasured rows is where jumps would show. The auto-scroll run did not drop frames.
- Streamed Markdown only re-parses the appended text if each update extends the previous one, so the
  generator cuts replies on whole tokens.
- The composer is floating, so the list reserves a fixed 116 px under the last row; a composer that grows
  to 8 lines covers more than that. A real version needs the composer's measured height.
- Tool-row expansion is keyed by item id; a list index is not stable once old items drop.
- Tree-sitter grammars are C libraries: each language adds to the build. Languages the generator does not
  emit are not enabled.
- JetBrains Mono ligatures turn `!=` into a single glyph; Electron's code font setting was not checked.
- No keyboard focus ring on the composer (the Kit textarea draws none when `appearance(false)`).

## Design review fixes (apple-design pass on the screenshots)

Fixed: uniform 32 px gaps made tool rows read as separate messages; tool rows now sit 2 px apart and
prose and blocks get 16 px above them. Checked and left: contrast of muted text (about 5.9:1 light and
dark), 12 px minimum text, hit sizes of the send button (28 px) and tool rows (28 px). Skipped: a visible
focus ring on the composer (needs a focus-within style the Kit input does not expose), code-font
ligatures, and a custom `MessageScroller` jump button (the Kit's is already round, labelled by tooltip).

# FUG-383: read-only Host API connection

## What it does

The app finds a running host, checks that it is trusted, says `Hello` (`CLIENT_KIND_APP`, API `v1`) and
`HostStatus`, then shows real data:

- Sidebar: `ListSessions` and `ListWorkspaces`, grouped by workspace as `Sidebar.tsx`, `sessionListModel.ts`
  and `frameModel.ts` group them: newest activity first, status from the host's state (`running`,
  `awaiting_approval`, `waiting`, ...), closed sessions folded under one `Closed · N` row (first 10 shown, no
  paging). The title is the vendor's title, else `<vendor> · <root>`. Not built: the branch and team tree
  levels (`sidebarTree.ts`), pending-request counts, rename and the other session actions.
- Transcript: the newest `TranscriptPage` (200 items) opens the selected session at the tail; scrolling up to
  within 3 rows of the oldest loaded item reads the next older page, one at a time, until `has_more` is false.
  The app opens on the first session of the first workspace; click another to switch.
- Live: `Subscribe` on `vendor-sessions` (any journaled change reads the list again, bursts coalesced, activity
  ticks ignored) and on `transcript:<session>` (the snapshot of open items, then `transcript.item` upserts).
  An item is identified by its item id, so one the host moves to a new sequence when it becomes durable
  replaces its provisional row instead of showing twice. Not built: `transcript-delta` (token-by-token
  growth of an open item shows when the host sends the item, not as it streams).
- States, in the main slot with a Retry where one helps: host not running (also looks again every 3 s),
  untrusted host (names the failed rule, "Nothing was sent to it"), version mismatch (names the host's
  versions), disconnected (connection lost; never shown as a normal end). A locked vault shows a banner over
  the transcript, "Unlock in the Electron app", and locked items read "Content is locked"; there is no unlock UI.
- Composer: stays, Send is disabled with the tooltip "Sending comes in a later step", Enter does nothing. No
  write RPC exists in the client and the transport allowlist would refuse one.

Row mapping (`src/transcript/map.rs`, following `rowSpec.ts`): user message to the user bubble, assistant
message to Markdown, `tool_call` and `command` to the tool row (label is the tool, detail is the command, path
or pattern from the tool input, output on expand), `file_change` and `turn_diff` to the diff block when the text
is a unified diff and to a code block otherwise, `usage` and `reasoning` and everything else to one muted
fallback line. Tool output is cut at 6,000 characters and a diff at 400 lines.

## Pointing it at a host

The data directory is `$SYNX_FUGUE_DATA_DIR` when set (it must be absolute), else `<user config dir>/Fugue`:
`$XDG_CONFIG_HOME` (absolute) or `~/.config` on Linux, `~/Library/Application Support` on macOS, as Go's
`os.UserConfigDir`. The socket path comes from `<data dir>/host.json`.

Scratch host (what the screenshots used): build a host from a worktree, give it its own data directory and
point both at it. The directory must be mode 0700 and yours.

```sh
mkdir -m 700 /tmp/fugue-scratch
SYNX_FUGUE_DATA_DIR=/tmp/fugue-scratch fugue serve      # a host that is not the real one
SYNX_FUGUE_DATA_DIR=/tmp/fugue-scratch cargo run --release
```

A host with sessions needs a vendor. Do not use a real vendor CLI for this: it spends quota. The screenshots
came from a throwaway Go test (not committed) that starts the in-process test host of `cmd/fugue`
(`startE2EHostWith`) in a scratch directory, with the vault set up for a throwaway password and the fake vendor
CLI of the failure-UX tests, extended locally with one scripted turn (assistant Markdown, Read, Edit and Bash
tool calls). It created two workspaces and three sessions, about 1,170 items in the biggest, and sent more
turns while the app ran to show live items.

The real host: start the app with no variable. It reads `~/.config/Fugue/host.json` of the owner and connects to
the host that is running there. Be aware that `--app-idle-grace` ties the host's lifetime to app clients, and
that the transcripts are private: use a scratch directory unless you mean to read your own sessions. The app
never starts the host and never sends a write call.

## Trust checks (ES-05)

Ported from the Go client (`pkg/client`) and checked before a byte is sent; any failure is the "untrusted host"
screen and nothing is sent (`src/hostlink/trust.rs`, `discovery.rs`):

| Rule | Go source |
| --- | --- |
| Data directory opened with `O_NOFOLLOW`, judged by the opened object | `trust_unix.go` `openTrustedDiscoveryFile` |
| Directory and `host.json`: owned by the current uid, no group or other bits, right kind | `trust_unix.go` `trustPrivate` |
| `host.json` opened relative to the directory with `O_NOFOLLOW`, read capped at 64 KiB, larger is untrusted | `hostfile.go` `ReadTrustedHostFile`, `openTrustedDiscovery` |
| Socket directory (through `stat`) private and ours | `socket_trust_unix.go` `validateSocket` |
| Socket itself (`lstat`, so a symlink fails) is a socket, ours, no group or other bits | `socket_trust_unix.go` `validateSocket` |
| After connecting, the peer's uid (`SO_PEERCRED`) is ours | `socket_trust_unix.go` `validatePeer`, `socket_trust_linux.go` `checkPeer` |
| Data directory resolution (`SYNX_FUGUE_DATA_DIR` absolute and cleaned, else `UserConfigDir/Fugue`) | `hostfile.go` `DataDir` |

Two additions over Go, both from the TypeScript hostlink: a relative socket path is untrusted, and a symlink
reported by `ELOOP` is named as a symlink. Platforms other than Linux and macOS are untrusted.

## Transport

`src/hostlink/` (about 1,100 lines, no file over 250): HTTP/2 prior knowledge (h2c) over the unix socket with
`hyper`, speaking Connect with binary protobuf (`application/proto`; streams use `application/connect+proto`).
One connection, never reopened by itself. Server streams read 5-byte envelopes; the end-stream envelope is
JSON and its error is returned; a body that ends without it, or a dropped connection, is `Unavailable`, never a
clean end. A version mismatch is read from the `unsupported_version` error detail, as the Go client does. It
runs on its own thread with a current-thread tokio runtime and talks to the UI through two channels (commands unbounded, updates bounded to 1,024), so the UI
thread never waits on the socket. A topic that ends is subscribed again with a pause that doubles up to 30 s,
and not at all after `not_found` or `permission_denied`. A unary answer and a stream envelope are each capped
at 32 MiB, and the send and header wait of a stream is timed out at 30 s.

RPCs used and the allowlist (`allowlist.rs`; anything else is refused in the transport before a request is
built):

| Path | Kind |
| --- | --- |
| `/fugue.host.v1.HostService/Hello` | unary |
| `/fugue.host.v1.HostService/HostStatus` | unary |
| `/fugue.host.v1.HostService/Subscribe` | server stream |
| `/fugue.vendors.v1.VendorService/ListSessions` | unary |
| `/fugue.workspace.v1.WorkspaceService/ListWorkspaces` | unary |
| `/fugue.transcript.v1.TranscriptService/TranscriptPage` | unary |

Host error messages are never logged. Nothing in the client logs data from the host; `FUGUE_PERF=1` prints only
counts and times.

## Link policy

Transcript text comes from a model or a tool, so a Markdown link or image in it is untrusted
(`src/transcript/links.rs`, one helper used by the Markdown row). gpui-base opens any URL scheme on one click
and loads any image URL unless the view is given handlers, so the view sets three:

- Click: only `http`, `https` and `mailto` (parsed with the `url` crate) are opened; any other scheme
  (`file:`, `smb:`, `vscode:`, `javascript:`, ...) is silently ignored. This is the rule of Electron's
  `desktop/src/main/hardening.ts` `EXTERNAL_SCHEMES`.
- Tooltip: hovering a link shows its real destination URL.
- Images: only inline `data:image/{png,jpeg};base64,` images are drawn, at most 2 MiB, 4096 px a side and 16
  megapixels (the size is read from the header with the `image` crate before anything is decoded, so a tiny file
  that claims a huge canvas is refused). GIF, WebP and SVG are not drawn. Everything else is a failed image
  and nothing is fetched, even if an HTTP client is added later. gpui-base's `image_source` resolver replaces its
  default `data:` decoding, so the helper decodes the inline image itself. gpui-base asks for the source on every
  render and measure, so each URI is checked once and remembered in a 32-entry cache (a rejected URI too).

## Tests

`cargo test --release`: 27 small unit tests, no window and no network, in line with "no UI tests; only tests
that lock structure". They cover the security rules only:

- `trust.rs` (`tempfile`): data directory at 0755, `host.json` as a symlink, at 0640, as a FIFO, at 64 KiB and
  64 KiB + 1, `dial_trusted` on a relative path, and a socket dialled from a 0700 directory but not a 0755 one.
- `discovery.rs`: relative or empty `SYNX_FUGUE_DATA_DIR`, `clean("/a/../b/./c")`.
- `envelope.rs`: an oversize length prefix refused from the header alone, an envelope split across chunks, two in
  one chunk, the flags.
- `wire.rs`: end-stream with an error, the `unsupported_version` detail, an end-stream that is not JSON.
- `allowlist.rs`: a path listed under the other call kind is refused, an inexact path is refused.
- `links.rs`: the scheme rule, and the inline-image rules (a PNG header claiming a huge canvas, GIF and WebP refused).
- `worker.rs`: a full update queue asks for a resync, a closed one stops.
- `age.rs`: host timestamps that would overflow read as unknown.

## Known gaps

- A stream reset (RST_STREAM) by the host is treated as a lost connection, not as a failure of that one call
  (finer handling is not built).
- Live items are not queued without bound: the update queue holds 1,024, and when the UI falls behind a live
  item is dropped, the newest page is read again and the topic is subscribed again. The host's snapshot holds
  only open items, so a gap of more than `PAGE_LIMIT` (200) items while the UI falls behind is still not
  recovered until the session is selected again.

## New crates

All are direct dependencies added by FUG-383. Types come from `proto/fugue/{host,vendors,transcript,workspace}/v1`
at build time (`build.rs`: `protox` parses, `prost-build` generates; no `protoc` binary).

| Crate | Version | License | C code or `build.rs` |
| --- | --- | --- | --- |
| `hyper` | 1.13.1 | MIT | none (pulls `h2` 0.4.21, MIT) |
| `hyper-util` | 0.1.22 | MIT | none |
| `http-body-util` | 0.1.5 | MIT | none |
| `bytes` | 1.12.2 | MIT | none |
| `tokio` | 1.54.2 | MIT | none |
| `rustix` (features `fs`, `process`) | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | `build.rs` (feature detection), no C |
| `prost`, `prost-types` | 0.14.6 | Apache-2.0 | none |
| `prost-build` (build only) | 0.14.6 | Apache-2.0 | none |
| `protox` (build only) | 0.9.1 | MIT OR Apache-2.0 | none |
| `base64` | 0.22.1 | MIT OR Apache-2.0 | none |
| `serde`, `serde_json` | 1.0.230, 1.0.157 | MIT OR Apache-2.0 | `build.rs` (feature detection), no C |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | `build.rs` (feature detection), no C |
| `image` (features `png`, `jpeg`; reads an inline image's size from its header only) | 0.25.10 | MIT OR Apache-2.0 | none |
| `url` (link scheme check, see "Link policy") | 2.5.9 | MIT OR Apache-2.0 | none |
| `tempfile` (dev only, the trust tests) | 3.27.0 | MIT OR Apache-2.0 | none |

Most of these were already in `Cargo.lock` through GPUI. 24 packages are new, all pure Rust: `prost`,
`prost-build`, `prost-derive`, `prost-reflect`, `prost-types`, `protox`, `protox-parse`, `petgraph`,
`fixedbitset`, `multimap`, `prettyplease`, `logos` (and its codegen and derive), `miette` (and its derive),
`beef`, `foldhash`, `hashbrown` (a second version), `tokio-macros` and `unicode-width` (a second version).

## Numbers

Measured on this machine under Xvfb with Mesa lavapipe (software Vulkan), release build, 1600x1000 screen,
scratch host, 3 sessions, the biggest with about 1,170 items. A software renderer holds more memory than a GPU
one, so the PSS is an upper bound for the same content.

| Metric | Result |
| --- | --- |
| Time to load the first page: request to rows applied (`FUGUE_PERF=1` prints it), 200 items of a session with about 1,170 | 20 ms (host round trip incl. decode 20 ms) |
| Same, a 16-item session | 5 ms |
| One older page (200 items) while scrolling up | 22 ms |
| Time from `main` to first paint (excludes the host) | 193 to 265 ms over 4 runs |
| Total PSS, big session loaded (first page), 6 s after the click | 146.5 MiB |
| Total PSS after 150 wheel steps up and one older page read | 148.1 MiB |
| Baseline, same harness, `FUGUE_DEMO=1 FUGUE_STREAM=0` (10,000 synthetic items) | 152.7 MiB, 161.8 MiB after the scroll |
| Baseline, same harness, host not running (state screen) | 137.9 MiB |

The 10,000-item synthetic list is still there for the FUG-380 numbers above; those were taken on a real GPU and
are not comparable to this table. The host-not-running row says what the frame, the fonts and the software
renderer cost before any data.

## What was hard

- GPUI has no bridge to an async runtime: a tokio thread owns the socket and the UI reads its updates from a
  channel (`tokio::sync::mpsc` wakes any executor, so GPUI's own can await it). A second, unrelated runtime is
  the price of using hyper.
- The host moves an open item to a new sequence when it becomes durable, so keying rows by sequence showed tool
  calls twice. Identity had to be the item id, with the sequence as order only.
- Reading a page near the top has to start from a paint, since the scroller does not report scroll
  position to its parent; the row renderer asks for the next page (deferred) when a row near the top paints.
- A transcript of a real host has kinds the synthetic one never had (usage, empty turn diffs, git-style
  diffs without hunk headers); each needed a row or a fallback.
- Unlock, version mismatch and a host that restarts mid-stream were not driven against a real host here: the
  vault of the scratch host is open, and the host has one API version. They follow the Go and TypeScript
  clients but are not shown in a screenshot.
