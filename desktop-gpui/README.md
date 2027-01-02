# desktop-gpui

Spikes for FUG-379, FUG-380 and FUG-383: the Fugue app frame (title bar, left rail, sidebar island, slot
islands) built natively in Rust with GPUI and GPUI Kit. FUG-380 added a 10,000-item streaming transcript and a
composer (synthetic data, still available with `FUGUE_DEMO=1`). FUG-383 connects the app to a real
`fugue serve` through the Host API (read-only at first; Accounts, FUG-390, adds the sign-in writes). It is a spike to judge look, feel, effort and speed. It is not a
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

## Logo (FUG-681)

`brand/` at the repository root is the only source; the client embeds its files by path, so a change there is not a
change the `gpui` job's path filter sees.

- Every window is opened with `window_identity::open` (`fugue-app`): app id `fugue-desktop`, which is the name a Linux
  `.desktop` file must have, and the icon `brand/web/icon-192.png`. GPUI gives the image to X11 only; a Wayland shell
  takes it from that `.desktop` file, which nothing here installs yet (a package installs `brand/app-icon/linux/`).
- The mark (`ui_kit::brand_mark`) is on the vault's create and unlock cards and on the Starting and Connecting screens.
  Error screens keep their status icons.

## Slot grid (FUG-429)

The frame's slots are a grid of up to 3 columns with up to 2 rows each. The state is `fugue_store::GridModel` (pure,
no drawing; its tests are `grid_model_*`); `fugue-app` draws it (`grid_view.rs`), and the header actions, the rail,
the title bar's Arrange layout menu and the keys all call the model through the frame (`grid_ops.rs`).

- Every module is one entity (Inbox, Accounts, Vault, and Teams, Tasks, SSH, API client, Database, ArgoCD once they have
  a view), so a kind that is open is focused, not opened twice. `Session`, `File`, `Memory` and `Empty` can repeat (see
  Several Session slots and Slot payloads). The first layout is 1-up with the Session.
- Split (right or down) makes an Empty slot and is off at 3 columns or 2 rows. Close of the last slot empties it.
  Move swaps with the neighbour; Make main swaps with the first cell. Arrange layout: 1-up, 2-up, 2x2 keep the open
  kinds in reading order. While a slot is maximized the others are not drawn but stay built.
- Gutters between slots resize the weights (no slot goes under 15% of its axis). `Ctrl/Cmd+1..6` focus a slot,
  `Ctrl/Cmd+Shift+Enter` maximizes or restores it (GPUI actions in `grid_keys.rs`).
- Screenshots (`shots/grid-*`) were taken from the real app on Linux with `FUGUE_DEMO=1`: `Xvfb`, Mesa lavapipe,
  XTest clicks and keys, `xwd`. The offscreen `shots` harness is macOS-only (`VisualTestAppContext`), so it has no grid scenes yet.

### Modules, rail sections and the sidebar (FUG-448)

`fugue-app/src/modules.rs` holds the one table of the kinds that have a view (`has_view`). The rail item, the Empty
slot's offer and the palette's "Open" command of a kind all ask it, so a module ticket adds its kind there (and draws it
in `slot_body`) and they follow; until then none of them shows (FUG-573). A layout saved by a newer build may hold a kind
with no view: its slot keeps its title, says the view is not in this version and offers the other modules, and the slot
and its payload are saved again as they were.

The sidebar shows the selected rail section (`Section`: Sessions, Tasks, API client, Database, ArgoCD). Sessions and
Database have content (`Section::has_view`), and a section with no view cannot be selected. One rule for both
(`modules::press`): the rail item selects the section and brings its slot forward, and pressed again while that slot is
the active one and the sidebar shows the section, it hides the sidebar. The Command Palette's Open never hides it
(`modules::command`). The app starts on Sessions. Inbox, Accounts, Vault, Teams, SSH and Code have no section and leave
it as it is. Naming trap: the rail's "Tasks" is `SlotKind::Workitems` (the task hub) and "Teams" is `SlotKind::Tasks`
(the team board).

A sidebar is a header, a bar under it and a list that takes the rest (`framed` in `sidebar.rs`). A change of section by
the pointer moves as a module change does, with the sidebar open before and after; from the keyboard or the palette it
is instant.

### Database sidebar (FUG-529)

The connections and their tree are the Database section's sidebar (`DatabaseTree` in `fugue-modules/database`, placed by
`render_sidebar`); the slot holds only the connection form, and a start page when no form is open (New Connection, and
Show Connections while the sidebar does not show them).

- **One workspace for both.** The tree lists the workspace the Database slot holds (`database_workspace` in
  `database_slot.rs`). New, Edit and Duplicate from the sidebar keep it; the rail item from a session of another
  workspace changes both. While the host has listed no workspace (not yet, or it is lost) both keep the last one; a
  host that lists none leaves both with none, which shows the global connections.
- **Rows.** "Global" and "Workspace · name", empty groups left out; connection, database, schema, folder by kind with its
  count, object. MySQL has its schemas directly under the connection. The store's open set is the only one
  (`open`/`close`/`is_open`), and nothing is read before its node is open: showing the sidebar reads the saved list and
  connects to no server. An object is only selected until FUG-453.
- **States** are rows under the node they belong to: loading, failed (Retry, Enter Password… or Edit…, by what would put
  it right; none where the host cannot list it at all, as for MySQL today), nothing in it, a cut list, a permission
  note, a schema that may not be used, the locked vault (names only,
  nothing unfolds). A user who may connect and not list (`database.query_failed`) still has the default database under
  the failure. What was open and lost with the host is asked for again, also when the filter or a hidden tree had it
  out of view; what lies under a folded node is left alone.
- **Passwords.** One that is not saved is asked for in a dialog and handed to the store (`provide_password`). The host
  takes it for the connection's id, so the dialog names `user@host:port`, and nothing is sent if the record no longer
  points there when Connect is pressed.
- **Marks.** The engine icon's place shows a spinner while a connection is read again and a pencil while its form is
  open, so neither hides under the More button. A long environment label with no room for a useful part of itself is
  not drawn; `prod` and the other short ones always are, and the tooltip says the whole of it.
- **Screen readers.** Every row is a tree item that says its name, what it is, its label and "no access".
- **Filter.** By name, over what is loaded, the window's own. Parents of a match are drawn open for the time of the
  filter (with no chevron) and what is open is not changed. What is said of the list (failed, locked) stays.
- **Keys and menus** are the virtual list's; the row menu is also behind the More button of a connection and the menu
  key or Shift+F10.
- **Forms.** A draft with changes is never replaced without its discard question. After a save the connection is
  selected and scrolled to, once the list that holds it is back; after a delete the selection goes to the neighbour.
  What cannot be opened (a form that is saving, a connection deleted elsewhere) says why and leaves the form as it is.
  The same holds when the discard question is answered after the slot moved to another workspace or the connection
  went: nothing is thrown away. A delete or password that is refused is said over the workspace it was sent from.
- **Showing a place.** `DatabaseTree::reveal` takes a node or an object, opens its parents, selects it and scrolls to it
  when it has arrived. The agent layer (FUG-514, FUG-515) uses the same function.
- The rows are a pure function of the store and the filter (`tree/build.rs`, tests in `tree/build_tests.rs`), built on a
  change of either and never in a frame. Tests drive the store with a played host (`fugue-store`, `database_fake.rs`,
  feature `test-support`).

### Code slot (FUG-496)

One slot per window (`SlotKind::Code`, `fugue-modules/code`) shows files read only, in tabs, for one workspace at a time.
The tabs, their scroll line and the Markdown view are kept per workspace (`CodeState` in `fugue-store`), also while the
slot is closed. A file is read only while its tab is in view, and read again when the window gets the focus back. The
host resolves every path and link; the client opens with the default app only what the host's answer allows.

A Markdown file opens for reading as one column of pieces, cut only between the blocks the Markdown parser reports
(`fugue-docview/src/pieces.rs`, on a thread of its own, off the UI thread). Only the pieces near the
screen are drawn (`ui-kit/src/measured_column.rs`): the place is a piece and how far into it, heights not yet known are
measured a few ms a frame and then no frame is asked for, and the pieces a selection runs over stay drawn. Ctrl/Cmd+A
goes to the source, which has the whole text. A file over 256 KiB is read in its source only: scrolling (p95 under 8 ms)
and a slot drag (under 10 ms) were measured up to that size in release. A document that nests deeper
than the view can draw, or takes over 3 s to read, is read in its source only (`depth.rs`; one reading thread a slot); nothing of it reaches the
view before that is known. While the slot holds a file it takes Cmd/Ctrl+W (close
the tab), Ctrl+Tab and Ctrl+Shift+Tab.

The colours of a file come from a child process (FUG-714): the app's own program with `--colour-child`, started at the
first file, kept for the next and ended after a minute of rest, at the vault's lock and with the app
(`fugue-native/src/colour.rs`; it has no environment, no log and nothing but its input and output). A grammar is C code
and one short text can take it gigabytes without asking the time, so the app never parses a file itself. A file not
answered in 2 s, or that makes the child grow past 768 MiB resident (2 GiB of address space on Linux), ends the child,
stays plain with its reason on a line under it and is not tried again. On macOS the resident size leaves out compressed
and swapped memory, so there the 2 s are the bound. The text is drawn plain at once and the colours and folds come in
when the answer is there, with no line moved (`ui-kit/src/code_file.rs`); the answer is checked as untrusted input
(`code_wire.rs`). A grammar gets the file without the middles of the long runs of letters and digits in its long lines
(`code_cut.rs`: fonts and images held as base64), up to 512 KiB of what is left. A block of the chat is still parsed on
the UI thread; a TypeScript or TSX one only up to 8 KiB.

In a page (not in an XML or XSD file or an `xml` block), `<style>` is coloured as CSS and `<script>` as JavaScript,
JSON or TypeScript by its `type` and `lang`, in the Code slot and in an `html` block of the chat (`code_html.rs`); the
first 64 such elements, closed ones only, under the deadline of the page; in a chat block all the TypeScript of a page
has the 8 KiB together. The Kit hands no line over 10,000 bytes to a highlighter: one that is that long only because of
its base64 gets its colours as decorations (`code_long.rs`).

The text of a message is drawn while it grows, so it is counted first (`depth.rs`), at every length. The counts only say
"harmless" or "ask": more than 100 containers on a line or more than 4096 `[` are shown as written, too slow to read. A
text is doubtful with more than 32 tags in one block, with a block that has a `[` and more than 1600 emphasis marks, or
with `script`, `style`, `svg`, `math`, `title` or another element read in a way of its own beside another tag. Where a
block of HTML starts is not guessed: with the opener of one that goes on over empty lines (`<pre`, `<script`, `<style`,
`<textarea`, `<!`, `<?`) anywhere in a text, its tags are counted over the whole of it. A doubtful text is shown as
written, with no word of why, until the message is whole; then it is read with the check of a document (`judged.rs`) by
the reader that also finds the file links (`linking.rs`): a small text where it is drawn, a larger one on a thread of
its own. No verdict is kept for a text that has grown: a later line can make a link of what was code. Over 64 KiB, with
more than 15 containers on a line, or with more than 8000 marks in one block, a doubtful text is not read.

The check reads the depth of the Markdown tree and the marks inside each image. Of HTML (`html.rs`) a block of more than
32 tags is shown as written, and so is a piece of several tags with another than a plain element: the view writes the
text of `script` and `style` out as it is, where it can come back as elements.

Known limits, all shown as written: an HTML table of more than 32 tags (a table written in Markdown is not counted); a
doubtful answer while it is written; a doubtful text over the limits of a read.

### Slot payloads (FUG-448)

`SlotKind` stays a small `Copy` enum; what a Memory slot holds is beside it (`GridModel::payload_in`, `slot_payload.rs`,
tests `grid_payload_tests.rs`). A Memory slot belongs to a workspace, one slot per workspace (`open_payload` focuses it),
and the payload follows its slot through moves and goes when the slot closes or changes kind.

The layout document uses Electron's key names (`session_id`, `workspace_id`). Every id is checked and bounded on read; a
Memory slot with no workspace is an empty slot.

### Several Session slots (FUG-435)

Each Session slot shows one session, with its own transcript and composer (a pane in the store, one per shown session;
the link follows up to 6). The slot to session map is in `GridModel` (`grid_sessions.rs`, tests `grid_sessions_*`), so a
session stays with its slot through moves, drops and presets, and no session is shown in two slots. After every grid
change the frame (`session_slots.rs`) tells the store the set of shown sessions and highlights the session of the active
Session slot (none when the active slot is something else).

- Sidebar click on a session: shown, so its slot is focused; else the active Session slot takes it; else it opens in the
  first Empty slot, then in a split to the right, and as a last resort replaces the active slot.
- Cmd/Ctrl+click: beside the active slot (first Empty slot, else a split to the right); at the grid's limits nothing changes.
- New session draws the draft in the active Session slot, or in a Session slot made as above; the slot shows the
  new session once the draft starts it. Closing a Session slot stops showing its session.
- A slot that changes module keeps its session aside (`GridModel::left`) and shows it again when it goes back to Sessions
  (FUG-653). It is not followed meanwhile, goes when the slot is closed, and is not saved with the layout. Shown in another
  slot by then, or one too many for the link, it is not shown and the slot has its placeholder.
- A refusal by the link (more than 6 sessions) shows a warning banner in the active slot. This is defence in depth:
  the grid caps at 6 slots, so the guard cannot fire today, and if it ever does the grid is not rolled back.
- A session's row marks the pull requests it created (FUG-685): an icon in the state's colour, with a count above one.
  Resting on a session's row, or Space on it in the tree, opens its card beside the sidebar, so no row is covered: the
  full title, the pull requests (Enter or a click opens one, at an address built from its repository and number) and the
  branch and folder, on one line cut in the middle with the whole of it in a tooltip. Escape closes it however it opened;
  a card the pointer opened takes no keyboard. From the keyboard, arrows move in it, left closes, and the keyboard goes
  back to where it was; a card that holds the keyboard stays while keys are used, though the pointer rests on a row. A
  request is marked once GitHub says it was made while the session's command ran, so it can appear a moment later. No
  such card opens while the team's card is up. The store asks `ListSessionPulls` only while a
  card is open (`fugue-store/src/pulls_model.rs`), so an idle window makes no call.
- Every shown session is pinned in the sidebar's tree reads, so the list reaches down to it (FUG-690). A typed filter
  hides rows whatever is pinned, so the store remembers the last title and workspace name of each shown session (at most
  6) and a slot header uses them while its row is hidden. A shown session the host stops listing (deleted or archived)
  is dropped from its slot once two complete, unfiltered listings in a row lack it (the first miss starts the second round by itself, and every workspace must have answered again); a session a draft just started, a
  filter, a failed read, an unread workspace or one answer out of order never does.
- The set of shown sessions is compared as a set: a swap, a drag, a preset that only reorders or a closed slot reads no
  tree again; only a session added to the set reads the workspaces once.

### Drag a slot by its header (FUG-434)

Drag a header's empty area (not its buttons) onto another slot. The drop zone of the target decides: the centre
40% x 40% swaps the two; otherwise the nearest edge puts the slot in a new column beside the target's column (left,
right) or into the target's column above or below it (top, bottom). The rule is `GridModel::can_drop` and `drop_slot`
(tests `grid_drop_*`): limits of 3 columns and 2 rows, counted after the source's emptied column is removed; a drop
that would break one, or lands where the slot is, is refused and shows no highlight. The dragged slot becomes active.
A maximized grid cannot drag. Escape cancels (`CancelSlotDrag`). The view side is `grid_drag.rs`; the screenshots are
`shots/slot-drag-*`, taken from the real app like the grid ones.

![2-up](shots/grid-2up-dark.png)
![2x2](shots/grid-2x2-light.png)

## Command Palette and Quick Open (FUG-431)

One overlay with two modes, drawn by the Kit's `Command` inside its `Dialog` (a scrim behind it, centred near the top of
the window; Escape or a click outside closes it and the focus returns to where it was; Escape first clears a typed query).
It opens and closes with no animation (see Motion).

- `Cmd+K` (`Ctrl+K`) opens the **Command Palette**; `Cmd+P` (`Ctrl+P`) opens **Quick Open**. With the palette open the same
  two keys switch its mode. They work with the focus anywhere in the main window, the composer included (the Kit's inputs
  bind neither: on macOS `Ctrl+K` is delete-to-end-of-line, and this uses `Cmd`). They are ignored while any text input
  the main window hosts has an IME composition: the sidebar filter, the composers, the Inbox answer fields, the Vault form
  and gate fields and the Accounts code fields (each module view exposes `is_composing`). The Settings window is a window of
  its own and never opens the palette. The chord hints come from one table (`shortcuts.rs`) that the bindings also read.
- Commands are one registry (`palette_commands.rs`: id, icon, title, group, search words, shortcut hint, predicate, action).
  Every action calls the handler a header button, the rail, the Arrange layout menu or a key already uses: New session,
  Split right, Close slot, Maximize/Restore slot, Layout 1-up / 2-up / 2x2, Hide/Show sidebar, Open Inbox / Accounts /
  Vault / Settings, Toggle theme, Zoom in, Zoom out, Actual size. A command the grid or the host refuses is listed greyed with its reason.
- Quick Open lists the workspaces first, then the sessions the sidebar's tree holds (`TreeState::quick_entries`). For the
  ones behind "Show more" it asks the host with the typed text, by the filter's read and one round at a time as the
  filter does (`session_tree_search.rs`), and adds what is not listed yet. Enter on a
  session is the sidebar's plain click; `Cmd/Ctrl+Enter` is its `Cmd/Ctrl+click` (beside the active slot), through the same
  `session_row_opened`. A workspace is unfolded in the sidebar (which opens if it was hidden), scrolled to and given the cursor.
- Match and rank (`palette_match.rs`): the query's spaces are dropped; a text matches when the query is a subsequence of it,
  ignoring case and accents (`viet` finds `Việt Nam`, `d` finds `đ`; NFC and NFD spellings agree, folded per character with
  a small Latin and Vietnamese table, and a combining mark never splits a word); the best alignment scores 16 per character, +10 at a word start, +12 right after the previous match,
  -3 per skipped character between matches, -1 per leading character skipped (ten at most). A hit on the secondary text
  (workspace name, group and search words) counts 40 less than one on the title. Ties: the shorter title, then the source
  order. Matched characters are drawn bold in the info colour. At most 50 rows are built; the footer says
  "Showing 50 of N. Keep typing to narrow." and the list is virtualised by the Kit.
- Vault Gate: the list is derived from the frame's own `gated` predicate and rebuilt only when its key (mode, query, facts,
  the tree's revision) changes, so streaming rows rebuild nothing. While gated, Cmd/Ctrl+P opens the Command Palette instead of
  Quick Open (which neither reads the tree nor searches, so no title, workspace name or status can reach the overlay); the Command
  Palette lists only the commands that work behind the gate (Toggle theme and the three zoom commands), because every other handler refuses there.
  What a pick may do is decided from the facts at the moment of the pick (`palette_decide.rs`, tested), so a vault that
  locks while the overlay is open turns a pending pick into nothing. A picked session takes the keyboard in its slot.

### Several main windows (FUG-430)

The title bar's New window button, `Cmd+N` (macOS) or `Ctrl+N` (elsewhere) and the macOS File > New Window open another
main window. All windows share ONE `SessionStore` (so one host link, one vault gate, one session tree, the preferences, the
approvals and the panes) and one `HostStart` (the host is started and restarted once for the app). What is a window's own is
`fugue_store::WindowState`: its saved layout (`LayoutStore`, under its own window id), the new-session draft and its
composer, and the row its sidebar lights. The grid, the slot to session map and the active slot are the window's frame's.

- Key rule: `Cmd+N` on macOS, `Ctrl+N` on Linux and Windows. Nothing binds `Ctrl+N` in the app, GPUI or the Kit's inputs (the
  grid uses Ctrl/Cmd+1..6 and Ctrl/Cmd+Shift+Enter, Settings Ctrl/Cmd+, and the theme Ctrl/Cmd+Shift+L), so no other key was needed.
- Window ids: a fixed pool of 8 (`WINDOW_IDS`; slot 0 is `MAIN_WINDOW_ID`, the rest are seven more fixed UUIDs). A new window takes the
  lowest id no open window holds and restores that id's record if there is one (so "window 2" comes back as it was), else the
  default layout. Closing a window keeps its record. The host caps saved windows at 16 and `DeleteWindow` is not offered to this
  client, hence the pool. At launch only the main window opens. With all 8 open the button is off with the tooltip
  "All 8 windows are open" and the key does nothing. Pure logic: `window_pool.rs` (tests `window_pool_*`, `the_pool_*`, `a_new_window_*`).
- Follow set: the link follows the UNION of every window's shown sessions, capped at `MAX_FOLLOWED` (6) for the whole app
  (`shown_union.rs`, tests in `shown_union_tests.rs`). A window whose change would push the union over 6 gets the "at most N sessions"
  banner in its active slot and its grid goes back to the last one the store took; nothing partial is sent. A session shown in
  two windows is one pane (one transcript, one composer store, one subscription) and stays followed until the last window stops
  showing it. Each window draws its own views of the pane; the composer text is mirrored (`composer_typed.rs`), so both windows show what is typed.
- A session the host stops listing (deleted or archived) is cleared from the slots of every window (`SessionsGone`).
- Quit semantics are unchanged: closing the last window does what closing the one window did (quit, or stay up while
  `background.lock` is held; macOS Dock reopen opens the main window). Closing another window only closes it: its layout is flushed
  and its sessions leave the union. The Settings window stays a singleton and closes with the last main window. The sidebar's
  filter text is the app's (the host filters the one tree), so each window's field shows it.
- Theme (FUG-433) is the global `ThemeState`, so every window follows it.

![two windows, dark](shots/multi-window-two-dark.png)
![two windows, light](shots/multi-window-two-light.png)
![the same session in both windows, dark](shots/multi-window-shared-dark.png)
![the same session in both windows, light](shots/multi-window-shared-light.png)

## Closable tabs, context menu and dialogs (FUG-450)

Three `ui-kit` parts that no module uses yet. Screenshots: `shots/uikit450-*` (a temporary demo window on Linux, demo data).

**Closable tabs** (`closable_tabs(id, tabs, active, on_event)`, `ClosableTab`, `TabEvent`, `TabHistory`). The caller owns
the tabs, their order and the active key, and answers every event:

- `Select`, `Menu`; `Close`: drop the tab and make active what `TabHistory::close` says (the tab used last, else a
  neighbour; call `used` whenever a tab becomes active). `Move { key, to }`: take the tab out and put it in at `to`.
- `Keep`: the tab was a `preview` and is to stay. A module that opens files on a single click shows them in one preview
  tab (marked with an eye) that the next one replaces; a double click, Enter, a first edit or a move keeps it.
- A tab is as wide as its title (88 to 240 px, then the title is cut in its middle) and the strip scrolls sideways; a
  change of the active tab scrolls it into view. In a slot's title bar (`in_title_bar`) the close button takes the place
  of the tab's icon, a button lists every tab when they do not fit, and no fade lies on the active tab.
- An unsaved tab shows a dot, which turns into the close button only under the pointer, and says "unsaved changes" in its
  tooltip and accessible name. Close: the button, a middle click, or Delete / Backspace on the focused strip. **Asking
  before unsaved text is lost, and Ctrl/Cmd+W, are the caller's.**
- Left, Right, Home and End select; Ctrl+Shift+PageUp and PageDown move the tab, as a drag does within its own strip;
  Shift+F10 and the Menu key ask for the menu.
- A tab opens and folds by width, at once under reduced motion. `id` names one strip: a slot that switches owner gives
  another id, or the old tabs fold away as the new ones open.

Not there: pinned tabs, dragging to another strip, reopening a closed tab. They come with the module that needs them.

**Context menu** (`ContextMenu`, `MenuItem`, `MenuEntry`, `is_menu_key`). Keep one `Entity<ContextMenu>`, draw it anywhere
in the view and call `open(at, entries, on_pick, ..)` on a right click, or at the focused item when `is_menu_key`. The
look and timing are the composer menus'. Arrows, Home, End, Enter, Space; Escape, Tab or a press outside close it (the
press goes no further) and the focus goes back. A disabled row writes its reason under its label. Limits: no submenus
and no type-ahead; a hint binds no key; do not draw it inside a dialog's body.

**Dialogs** (`open_dialog(spec, on_submit, window, cx) -> bool`, `DialogSpec`). Over the Kit's `Dialog`.

- `DialogSpec::confirm(title, action)` with `.message(..)`, `.destructive()`, `.type_to_confirm(name)`; `DialogSpec::form(title,
  action, |busy, window, cx| fields)` with `.changed(..)`, `.ready(..)`, `.composing(..)` (give it for every field an input method
  can write in). The caller keeps the fields' state and turns them off while `busy`.
- `on_submit` returns `Task<Result<(), SharedString>>`. While it runs the buttons are off, Escape does nothing and no
  second submit starts; `Ok` closes; `Err` keeps the dialog with the message and the typed text. The message is shown as
  is: never a path or a secret.
- Cancel is first and takes the focus of a dialog with no field; a form or a typed name takes it into the field. Enter on
  a focused button presses it. Enter elsewhere submits a form or a plain confirm, never a destructive one. A click on the
  dim layer closes unless the dialog is busy, a name was typed or the form changed.
- A name to type is shown with every hidden, control, bidi or unusual space character written as `\u{..}`, and that
  written form is what matches: exact code points after outer space is trimmed, so composed and decomposed spellings
  differ (the name is selectable to copy).
- One at a time: `open_dialog` answers `false` while any dialog (the palette too) is up or overlays are barred.

**The vault gate.** The frame calls `bar_overlays(gated, window, cx)` on every draw, so in every main window a shell
dialog or menu is gone in the same frame the gate appears (no animation, not even the dim layer) and none opens behind
it. A submit that was running is not stopped; its result is dropped. A window with a root of its own that gets a gate
(Settings has none today) must call it too, or `dismiss_overlays(window, cx)`. The caller must not keep secrets typed
into a form's state after `on_submit` or after a dismissal: the shell drops its own handles, not the caller's entities.
The command palette is not touched by either call.

## Build and run

From the repository root:

```sh
task gpui:build        # release build, at low priority
task run               # build the Rust host into bin/, gpui:build, then start the app (the default desktop build)
task run -- args       # arguments after -- go to the app
FUGUE_STREAM=0 task run
```

Or by hand:

```sh
cd desktop-gpui
cargo run -p fugue-app              # debug
cargo run -p fugue-app --release
cargo clippy --workspace --all-targets --release -- -D warnings
cargo test --workspace --release
```

- With no switch the app looks for a host (see "Host API connection"). If none answers it starts one (see "Host start"). `FUGUE_DEMO=1` keeps the FUG-380
  synthetic data and does not connect at all.
- Environment switches, all booleans: `1/true/yes/on` or `0/false/no/off`, case-insensitive. Unset uses the
  default; an unknown value uses the default after one warning on stderr.
  - `FUGUE_DEMO` (default off): `1` shows the synthetic transcript and never opens the host socket. The
    three switches below only act in demo mode.
  - `FUGUE_STREAM` (default on): `0` stops streaming.
  - `FUGUE_AUTOSCROLL` (default off): `1` sweeps the list instead of following the tail.
  - `FUGUE_STREAM_CAP` (default off): `1` drops the oldest item per arrival so a long run holds 10,000 items.
    Without it the default run grows without bound, about 1,200 items per minute.
  - `FUGUE_LOAD=full` (demo only): the ES-E01 full-load state (see "ES-E01 full load").
  - `FUGUE_PERF` (default off): `1` logs time to first paint and frame intervals to stderr.
  - `measure.sh idle|stream|scroll` drives them and reads `/proc` (see Measurements).
- Light/dark (`fugue-app/src/theme.rs`): the first paint uses the system appearance. Once the link is up the stored
  `theme_mode` (Settings, Appearance) is read and applied to every window; the system appearance drives the theme
  only while the stored mode is `system`. A failed first read, or a newer document, stays on the system appearance
  until a reconnect or Settings reads it again. `FUGUE_THEME=dark|light` pins the theme over all of it.
  `Ctrl+Shift+L` (`Cmd+Shift+L` on macOS) is a session-only override that ends at the next stored-mode change, or at
  a system appearance change while the stored mode is `system`.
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

## Host start (FUG-398)

The app starts and watches its own host, as the Electron app does (`desktop/src/main/host*.ts`), in `fugue-native`.

- The binary is `fugue-hostd` next to the app's executable; a cargo run (the executable sits in a `release` or `debug`
  directory) uses the repository's `bin/fugue-hostd`. There is no PATH fallback. `task run` builds it, with
  `fugue-mcp-bridge` beside it (`task run:gpui` and `task run:rust` are aliases). The binary and its directories must pass the same checks as the Electron
  app: real files, owned by you or root, not writable by others (a group-write bit counts only on your own private group).
- `fugue-hostd serve --app-idle-grace` is run with no shell, its own process group, stdout and stderr in a new 0600
  `logs/host-<n>.log` (five are kept; the Rust host starts the next one before one reaches 20 MiB), and an allowlisted environment (`HOME`, `PATH`, `XDG_RUNTIME_DIR`,
  `XDG_CONFIG_HOME`, `TMPDIR`, `LANG`, `SYNX_FUGUE_LOG_LEVEL`, and `SYNX_FUGUE_DATA_DIR`). The login shell is asked once for PATH
  (3 s, 1 MiB) and the answer is merged with the inherited PATH and well-known directories so the host finds `claude`,
  `codex`, `agy` and `gh`. PATH is never logged.
- The app polls for the host for up to 10 s. Exit code 8 (data directory in use) and 9 (store unsupported) have their own
  screens; any other early exit, a timeout, an unsafe executable and an untrusted data directory have one each.
- Background mode: `background.enabled` in the data directory turns it on (`--background-on` and `--background-off` set it and exit). While it
  exists the app holds `background.lock` (0600, one live owner) and a second connection that says `APP_BACKGROUND`,
  and closing the last window leaves the app running. Without it the app quits with its last window.
  macOS reopens a window from the Dock icon. On Linux nothing does: a second launch does not reach the running
  instance (there is no IPC for it yet), so in background mode a closed window stays closed until the marker is removed
  (the app then quits) or the app is restarted.
- A terminal launch skips the login-shell probe (the shell's PATH is inherited already). The probe answers from what
  the shell had written when it exited, so a background child left by an rc file cannot stall it.
- The host is started as a plain child, not a group leader, and `fugue serve --app-idle-grace` calls `setsid` itself
  (EPERM ignored), so it has no controlling terminal.
- A lost connection is dialled again on its own, after 1 s and then every 2 s until one connects, so a dead host
  reads as "not running" (FUG-662). A host that died (it leaves `host.json` behind) is then started again,
  at most four times, after 1 s, 2 s, 5 s and 10 s; a connection that held for a minute, and Retry, give the four
  back. While such a restart waits, the screen says the host is starting. A host stopped on purpose takes
  `host.json` with it and is left stopped, as are a version mismatch and a
  failed start; a start failure is forgotten once a host answers. The vault of a restarted host is locked; an
  unlock reads the open sessions again. The host gives at most its newest rows: a session holding more keeps the
  view on the row it shows, and the older rows are paged in again on the way up (a reader above them lands on the
  oldest row given). Retry on "not running" starts the host at once.
- The repository's `bin/` is known only to builds with the `dev-host` feature (on by default in `fugue-app`; package with
  `--no-default-features`). Only its directory is resolved, so a symlinked host in `bin/` is refused.
- Always set `SYNX_FUGUE_DATA_DIR` to a scratch directory when trying this; the default is your real data directory.

### The Rust host (FUG-629, the default since FUG-694)

The app starts `fugue-hostd`. `SYNX_FUGUE_HOST_IMPL=go` starts the Go host `fugue` in its place (unset, empty or `rust`
keep `fugue-hostd`, and any other value starts nothing); the contract tests keep the Go host, nothing else needs it.

```sh
task run                                        # builds fugue-hostd, fugue-mcp-bridge and the app, and starts it
task build && SYNX_FUGUE_HOST_IMPL=go task run  # the Go host
```

- The switch only says what to start. A host that already runs is used, whatever its kind, and is never stopped: quit
  Fugue and wait ten seconds first. The line `fugue-hostd started` in `logs/host-<n>.log` says the Rust one serves.
  The Rust host first finishes the changes of a turn that just ended and a clean-up of the turn snapshots, which can
  take it a few minutes more: before switching back, wait for `fugue-hostd stopped` in that log.
- A host that still runs is used without saying so. Settings > Host & Background shows which one serves:
  `Host version rust-0.0.0` for the Rust host, `Host version dev` for a Go host built by `task build`. If it is the
  wrong one, stop it with `pkill -f "bin/fugue(-hostd)? serve"` and start Fugue again.
- The Rust host serves less than the Go host; [docs/ports.md](../docs/ports.md) lists what is missing (FUG-629).
- Before its first write to data the Go host wrote, it copies `fugue.db` and the accepted workspace configurations to
  `backups/pre-rust-<n>-<id>` in the data directory (private modes; the first copy and the two newest are kept), and
  does not start when the copy fails or the disk has no room for it. A large database takes minutes on a busy disk: the
  app waits up to ten minutes for a Rust host that is still running, and `logs/host-<n>.log` says when the copy starts
  and ends.
- The way back needs nothing: the Go host opens what the Rust host wrote. To drop what the Rust host wrote as well, with
  no host running: `bin/fugue-hostd restore-backup` lists the copies with their date and size, and
  `bin/fugue-hostd restore-backup <name>` puts one back. Both act on `SYNX_FUGUE_DATA_DIR`, or the default data
  directory. What it replaces stays in `backups/replaced-<n>-by-restore`; the command says so, and the same command with
  that name puts it back.
- A restore brings back the database and the accepted configurations only. A `fugue.toml` the Rust host rewrote stays as
  it is, and a workspace directory removed by deleting the workspace does not come back.
- The turn snapshots in `snapshots/` are shared by both hosts and are neither copied nor restored. The Rust host also
  cleans them up, which the Go host never does: it removes those of a project that is gone or unused for 30 days.
- A restore that was killed leaves the old database or the copy in place, never none. The next start of the Rust host or
  the next `restore-backup <name>` undoes or finishes it, and the list says until then that a restore has not ended.
  Run `restore-backup <name>` again before going back to the Go host: killed right after the database took its name,
  the accepted workspace configurations are still the newer ones until then.
- A Rust host that is killed with `SIGKILL`, or crashes, can leave git commands of the turn snapshots running: let them
  end (`pgrep -f 'git.*/snapshots/'` lists them) before starting the Go host.
- A restore is refused while another program is reading or writing the database.
- A copy holds everything the database held then. What was sealed stays sealed, but a secret deleted since and a session
  purged since are still in it, and with an old copy an old master password still opens the data key.
- Nothing removes a `replaced-*` directory, and nothing removes copies by age. To free the space, delete the directories
  under `backups/` that are no longer wanted. After the trial, with no host running, delete them all:
  - Linux: `rm -rf -- "${SYNX_FUGUE_DATA_DIR:-${XDG_CONFIG_HOME:-$HOME/.config}/Fugue}/backups"`
  - macOS: `rm -rf -- "${SYNX_FUGUE_DATA_DIR:-$HOME/Library/Application Support/Fugue}/backups"`

## Direct crates

| Crate | Version | License |
| --- | --- | --- |
| `gpui` (Zed's standalone GPUI) | 0.3.0 | Apache-2.0 |
| `gpui-component` (GPUI Kit, longbridge/gpui-kit) | 1.2.0 | Apache-2.0 |
| `gpui-kit-assets` (Kit icon set, Lucide) | 1.2.0 | Apache-2.0, icons ISC |
| `gpui_platform` (window-system backend: Wayland, X11) | 0.3.0 | Apache-2.0 |
| `gpui-base` (the Kit's base layer: the reduced-motion preference) | 1.2.0 | Apache-2.0 |
| `ashpd` (XDG portal, Linux only) | 0.13.13 | MIT |
| `futures-util` (the portal's change stream, Linux only) | 0.3.34 | MIT OR Apache-2.0 |
| `mermaid-svg` (diagram source to SVG, FUG-701; in the child process only) | 0.8.0 | MIT |
| `resvg` (SVG to pixels, FUG-701; in the child process only) | 0.49.0 | Apache-2.0 OR MIT |

`gpui` and `gpui-component` are the two crates the spike is about. `gpui_platform` is required to start a
GPUI `Application` (the Kit umbrella crate `gpui-kit` normally hides it). `gpui-kit-assets` supplies the
Lucide icons. Inter and JetBrains Mono are read from `desktop/src/kit/fonts/` at compile time (SIL OFL; JetBrains Mono's
licence is `desktop/src/kit/fonts/JetBrainsMono-OFL.txt`), so the two frames cannot drift apart. Everything
else in `Cargo.lock` is transitive.

The lock includes weak-copyleft MPL-2.0 packages (`cbindgen`, `dwrote`, `option-ext`) and no GPL-only packages.
The tree-sitter crates are MIT and compile C through `cc`; `tree-sitter-json` comes in
through the Kit's `tree-sitter` feature. The other grammars are ours, listed in `docs/dependencies.md`, and
`crates/ui-kit/src/languages.rs` says which tag or file name asks for which.

## Patched GPUI crate

`gpui_platform_linux` comes from the public fork [`syurodev/gpui`](https://github.com/syurodev/gpui), branch
`fugue/0.3.0`, pinned by full commit in the `[patch.crates-io]` table of `Cargo.toml` (FUG-702). Version 0.3.0 ignores
`wl_pointer.axis_stop`, so touchpad scrolling on Wayland stopped dead when the fingers lifted. Every other gpui crate is
the published one.

The branch is the 0.3.0 release commit (`531fd5df`) plus:

1. upstream PR [zed-industries/gpui#1028](https://github.com/zed-industries/gpui/pull/1028) (scroll momentum), with its
   author kept;
2. our fixes to it: the release speed ignores a single odd event and drops when the fingers slow down; rested fingers
   start no fling; only a quick flick adds to the speed of the last one, with a limit; a fling waits until every moving
   axis has stopped and ends when a modifier changes; the crate's licence file is a file, so the packages carry it;
3. a build change: the crate asks for the other gpui crates by version, so the lock file keeps one copy of each. The
   fork's root `Cargo.toml` points them back at its own sources.

To update: commit on the branch (never rewrite it), run `cargo test -p gpui_platform_linux --features wayland,x11` in
the fork, tag the new commit `fugue-0.3.0-<n>` and push both, so the pinned commit stays reachable. Put the commit id in
`rev` and run `cargo metadata` here to rewrite the lock entry. Check that `cargo tree -d` shows no second gpui crate and
that the lock diff changes only this crate's source; `internal/arch` fails a patch the lock does not use. To move to a
newer GPUI: make a branch from its release commit and apply the three changes again. **Drop the fork** (the patch table,
this section and nothing else) when a GPUI release contains #1028; check then whether our fixes are still needed.

A compositor without the hold gesture (`zwp_pointer_gestures_v1` below version 3) does not report fingers that only rest
on the touchpad: there a fling stops on movement, a click or a key.

## Motion

**Reduced motion** is `App::reduce_motion`, one flag for all windows; changing it redraws them. In order:

1. `FUGUE_REDUCE_MOTION` (`1/true/yes/on` or `0/false/no/off`): wins over the desktop in both directions, for the whole run.
   Any other value is ignored after one warning.
2. The desktop's setting, at launch and while running:
   - Linux: reduced when the XDG portal says `org.freedesktop.appearance` `reduced-motion` = 1, **or** when
     `org.gnome.desktop.interface` `enable-animations` is false. The second is needed because GNOME 50's portal does not
     turn that switch into `reduced-motion`. Both are followed through the portal's change signal.
   - macOS: `NSWorkspace.accessibilityDisplayShouldReduceMotion`, read at launch and again whenever a Fugue window becomes
     active. The system's change notification has no safe binding (the workspace forbids `unsafe`), so a change made while
     Fugue stays frontmost applies at the next activation. Not compiled or run for macOS yet.
3. Otherwise motion is on: no portal, no key, or a value of another type changes nothing, and nothing waits for the portal.

Scroll momentum after the fingers leave a touchpad is ordinary scrolling, as on every desktop, and stays on under reduced
motion. On Linux it comes from the patched `gpui_platform_linux` (above), on macOS from the system.

The Kit does the portal's `reduced-motion` and the macOS read itself (`gpui_base`); `fugue-app/src/reduce_motion.rs` adds
the override, the activation re-read and the GNOME switch.

**A window that is not in front** leaves out the motion an agent can set going, as under reduced motion
(`ui_kit::motion_off`): rows that arrive or change height, the slide to a sent message or the end, new words of a
reply, arriving approvals, diagrams and grid slots. Running shimmers and activity dots go on, at half the speed, so a
glance still tells that the agent is at work. Such a window is drawn at most ten times a second
(`ui_kit::FRAME_BEHIND`, GPUI's `inactive_frame_interval`), whatever asks for the frame, a streamed reply too; scrolling
it is not held to that. What a press plays (a module switch, tabs, a card's morph) and the Kit's own components, such
as a skeleton, are left as they are. The test platform opens every window behind, so a test of motion calls
`window.activate_window()` first.

**Where motion is allowed.** Fugue draws the fade of a transcript row that arrives live, the morph
of a pill or a team lead's row into its card (FUG-590, FUG-591; `ui-kit/src/morph.rs`: one linear progress, 460 ms to
open and 380 ms to close, cubic ease-in-out geometry with no overshoot, shared avatars on a parabola). Both cards share
one shell (`fugue-modules/session/src/card_shell.rs`). A card without a footer ends after its last row and stands just over its pill or row, which a second press closes it from; one with the Now bar, or hanging from a row, covers its anchor.
A sidebar row's own card (FUG-685, `pull_card.rs`) does not morph: it fades in and slides out from the sidebar in
300 ms and goes back in 220 ms, and under reduced motion only fades.
Both cards, the sidebar's too, have the surface of a composer panel (FUG-608): no border, `panel_fill`, `RADIUS_PANEL` and
the soft shadow (`panel_shadow`), with `panel_hover` under a row and as the fill of the Now bar. The composer (FUG-578) has four: a panel or menu grows out of its chip (300 ms)
and shrinks back (220 ms: the content fades first, the surface last), the lines above the field fold in and out, the second
Stop and the highlights slide, and the box of a new session glides to its place (420 ms). Every opening has its closing, a
reversal goes on from where it is, and under reduced motion panels and lines only fade and nothing travels. New motion:

- is built only in `crates/ui-kit` (`internal/arch` fails an animation or a frame request anywhere else); its helpers
  live in `ui-kit/src/motion.rs` and `morph.rs`, and every
  helper draws the final state with no frames under reduced motion;
- takes the duration of a morph or a tween from the table in `ui-kit/src/timing.rs`, by role: `Opening` (what opens and
  closes) and `Follow` (a value after its target, with its easing). For these two a module can only name a role; a new
  duration is a new role there. The Kit's `theme().motion_tokens()` are what its own components use, and Fugue reads one
  of them, `duration_normal` (180 ms), for the fade of a slot that moves and of a placeholder (`fade_time`). The row fade's
  timing is a rule of `fugue-store/src/row_motion.rs` (160 ms, linear, 60 ms apart);
- is brief, cancellable, never the only carrier of meaning, and only where it helps on something not used constantly;
- is never added to virtual-list rows' layout, the data grid, the log view, streaming text, keyboard-driven slot
  focus, or the opening of the Command Palette and Quick Open. The transcript is the one list whose rows' heights and
  streamed words move (below). A diagram that took a skeleton's place in a row also grows from the skeleton's height to
  its own in 220 ms (`Follow::RESIZE`, FUG-701), once, only in a block in view and not under reduced motion.

**The transcript moves (FUG-726;** the owner's choices on FUG-650, 2027-01-01). In the rows of a Session and of a
subagent's run:

- A block whose height changes slides there on a critically damped spring (`ui-kit/src/grow.rs`, `spring.rs`): a row
  that arrives live, a detail that a press opens or closes, a tool line or a code block that comes in. What is below
  moves with it, and a block that closes is rolled up, not faded. A block younger than 300 ms, one whose width changed
  and what a key pressed are taken at once.
- Words added to a reply that is being written fade in (the Kit's `TextView::stream_fade`), and the header of a running
  work group fades in as it moves to its next step (`arriving.rs`, 280 ms).
- A Session slides to a message just sent and, on "Jump to latest", to its end (`way_back.rs`,
  `fugue-modules/session/src/to_end.rs`): it gathers speed and brakes, and a long way is cut to two views short of the
  end first. A reader who scrolls on the way keeps their place. The Subagents slot's button and a key pressed on the
  button jump.
- Under reduced motion, and in a window that is not in front, all of it is at once.

**Layout changes and module switches** (approved by the owner 2026-12-25 on a mock). A layout change made with the
pointer (split, close, maximize, preset, move, sidebar) and a module switch may move; the same from the keyboard or the
Command Palette is instant. The slot changes (FUG-634), the sidebar (FUG-639) and the
module switch (FUG-638) move, below.

**Module switch (FUG-638).** A rail press or an Empty slot's offer that changes a slot's module fades the old content
out in 90 ms while the new one, starting 60 ms after the press, fades in over 180 ms and travels 8 px (`easing_enter`): up
into place when its rail item is below the old one's, down when it is above. The header's icon and title change the same
way, and the wash behind the rail's active item slides there in 180 ms (it fades where no item is active). A press on a
module that already has a slot only moves the focus and the wash. `ui-kit/src/module_switch.rs` is the motion,
`fugue-app/src/module_switch.rs` what a slot shows during it.

- What leaves is a picture: it takes no press and no focus, and any key ends the switch. The new content is laid out at
  its final size and takes focus and clicks from the first frame.
- A second switch inside the fade goes on from what is on screen, with one picture at most. A vault lock drops it in the
  same frame; a timer drops it where no frame is drawn, and closing the slot drops it with the slot.
- From the keyboard, the menu or the Command Palette, and when another session is chosen, the switch is instant. Under
  reduced motion it is a short fade with no travel.

**Small changes of state (FUG-637; `ui-kit/src/state_change.rs`).** A chevron turns in 120 ms (`Follow::STATE`) and what
it opened in the transcript fades in over `duration_normal` as its height slides there; closing rolls it up. A status
dot in the session tree and the Copy button's tick change over 120 ms, and the rail's Inbox dot comes and goes over
180 ms (`Follow::BADGE`). Chevrons and fades play only after a press: the store keeps each press by the row's key, so a
row scrolled back, a list shown again or a group the host opens is drawn as it ends up. A second press turns the chevron
back from where it is. From the keyboard, and under reduced motion, a chevron does not turn and nothing fades in; the
dots follow the host either way (at once under reduced motion). None of this loops.

**Slots that move (FUG-634).** The model changes at once; only the drawn rectangles follow. A split grows the new slot
from the edge it splits, and a close folds the slot into the boundary between its neighbours (or the outer edge) while
they take the room: 280 ms (`Opening::FRAME`, the Kit's `easing_move`), the new or closed slot fading over
`duration_normal`. A move, make main, a layout preset and a drop made with the pointer carry each slot to its new place
the same way. A maximize grows the slot to the whole grid and a restore shrinks it back; the others fade where they are
over `duration_normal` and take no input until the change arrives. The slot the user acted on (for a preset, the active
one) is drawn over the others, so a move across columns passes over the slot it trades places with.
`fugue-app/src/grid_geometry.rs` holds the rectangles (pure, tested), `grid_motion.rs` draws them and
`ui-kit/src/travel.rs` is the one clock. At rest the grid is the flex layout again and no frame is asked for.

- A slot's body is laid out at the width it ends at, so its text wraps once. A Session's reading column (`READING_COLUMN`)
  starts where it would in a slot at rest as wide as the moving frame, so it does not jump on the first frame and the start
  of a line is never cut off; an Empty slot's choices stay in the middle of the frame, and any other body is centred and
  never starts left of it. In a slot that stays, the
  body is as tall
  as the frame, as under a gutter drag. A new or closed slot keeps its whole size and is clipped, a closed Session held to
  the bottom. The header follows the frame.
- A second change starts from what is drawn. A layout change from the keyboard or the palette, a resize or a gutter ends the
  movement at once; reduced motion never starts one.
- A closed slot keeps its views until it has folded away. It takes no press, wheel, drop or focus, is not drawn twice if
  what it showed opens elsewhere, and goes on showing the text, lines and chips it had. The vault gate drops it in the same
  frame. A window that draws no frame drops it from a timer, after one to two spans of the movement.

**The sidebar (FUG-639).** A press on the title bar's button or on the Sessions rail item slides the sidebar out from
under the rail and back, with the same 280 ms, curve and 180 ms fade; the menu, the shortcut and the Command Palette
stay instant. The sidebar keeps its own width and is clipped at the left edge of the area it shares with the grid, so
it never shows past the rail. The grid's room is the rest of that area: both widths are known before the first frame,
and the slots are laid out once, at the final one.

- A slot change and a sidebar change share one movement and one clock. Either of them starts a new one from what is
  drawn: a split while the sidebar leaves takes the sidebar on from where it is, a slot still folding goes on folding
  as the sidebar moves, and a second press turns the sidebar round. A keyboard or palette change, a resize or a gutter
  ends all of it at once.
- While it leaves it takes no press or wheel, and the keyboard goes to the active slot and cannot come back. Its
  filter, scroll place and selection are kept. A card hanging from a row is shut first.
- Because the width is the final one from the first frame, a body that wraps at its width (a narrow Session, an Empty
  slot's buttons) wraps as it will at the end, and is clipped or leaves room until the frame gets there.

**The unlock (FUG-636).** When the vault gate goes, the rail and what is on the sidebar and the slots fade in over
`duration_normal` (`Reveal` in `ui-kit/src/appear.rs`). The panels themselves are solid from the first frame, like the
gate's: one that faded in too would show the darker window through it, a dark blink. Opacity only: everything is laid out where it belongs and takes focus and clicks
from the first frame. Locking does not move: the gate, or the link screen, is drawn in the same frame, also half way
through the fade, and nothing of the app is built behind it. A window fades only for a gate it drew itself, the loading
one included, so a window opened on a vault that is already unlocked shows at once. Reduced motion draws it as is.

**Arrivals and waiting (FUG-574).** Opacity only, set from the time since the thing arrived
(`ui-kit/src/appear.rs`): the element is a plain `div` before, during and after, frames are asked for only while it is
below 1, and reduced motion draws it as is.

- A session or workspace the host adds while the tree is shown, and a request added to the Inbox, fade in with
  the transcript row's timing (`fugue-store/src/arrivals.rs`, over `RowEnter`). An item is known by its id, so a first
  listing, a fold, a filter, "Show more", a scroll or a reconnect shows nothing new.
- A view waiting for the host (session tree, transcript, Inbox, Accounts, the vault and its secrets, subagents,
  Settings) shows a placeholder only if it is still waiting after 300 ms. The wait is a timer, and the placeholder does
  not loop.
- `FUGUE_DEMO=1 FUGUE_DEMO_MOTION=1` plays it: an 8 s wait, then sessions and requests arrive every 3 s.

The Kit's own components (dialog, tooltip, notification, tabs, switch, checkbox, the Select dropdown, spinners) animate by
themselves and honour the flag; do not wrap them again. Its popover and popup menu (the slot and
layout menus) have no motion, and none is added: they are used often, and the Kit drops them from the tree in the frame
they close, so a fade out would take a patched copy. Its Select dropdown fades in only, for the same reason. Inline
banners appear at once, except the stopped banner below.

**Approval cards and the stopped banner (FUG-635)**, in 180 ms (`Opening::NOTICE`). A card in the transcript takes its
whole room in the first frame and only fades in, so no button moves under the pointer; one the host no longer lists
fades and folds away, and the next takes its place. The stopped banner and its failure line fold both ways, and the
composer does not move. What was already there when a session is opened shows at once. What is leaving is drawn as it
last was, takes no press or key and sends nothing; a locked vault or another session drops it at once, and a timer drops
it where no frame is drawn. A card that arrives or goes moves every card of its session, so each ignores clicks for
`MOVE_GUARD`. Under reduced motion both only fade. The Inbox's cards are unchanged. The views are
`approval_tail.rs` and `stopped_banner.rs`.

A loop that runs for as long as work does caps its own frames: the activity dots step 20 times a second on one shared
clock (`Animation::repeat_synced().with_steps`), so any number of them asks for the same 20 frames. The Kit's spinner
and shimmer take no cap and draw at the screen's rate while the window is in front.

![a row mid-fade, dark](shots/motion-row-fade-dark.png)
![a row mid-fade, light](shots/motion-row-fade-light.png)
![the same rows with reduced motion, dark](shots/motion-row-reduced-dark.png)
![the same rows with reduced motion, light](shots/motion-row-reduced-light.png)

The Command Palette and Quick Open as they appear at once: `shots/motion-palette-*`, `shots/motion-quickopen-*`.

## Diagrams (FUG-701)

A closed ```` ```mermaid ```` fence is drawn. Its header holds a switch between the picture and the source; the choice
holds per block while the app runs. A source that cannot be drawn shows its code and one reason.

A diagram's source comes from a model, so it is parsed and drawn by a child of the app's own program
(`--draw-diagram`), which gets an empty environment (but `HOME`), `/` as its directory, the request on its input and
no error output. It opens no window, socket or log, and ends when its input closes. The library writes some values of
a source (a `style` line) into its SVG as they are, so a source can put elements there: both of the SVG reader's image
resolvers give nothing, no stylesheet is loaded, and a test draws such a source.

| Limit | Value | Held by |
| --- | --- | --- |
| Source | 64 KiB | the app and the child |
| Picture | 8192 px a side, 16 megapixels; inline at most 640 px high, the zoom view 3072 px a side | the child scales down, the app checks before it allocates |
| Inline width | the block's, but not under 0.7 of the diagram's own size: a wider one scrolls sideways; a very high one is shrunk by the height | the child, the block |
| Zoom view | opens fitted whole, a small diagram at up to twice its own size | the viewer |
| Too large | under a quarter of its own size for the bounds: not drawn | the child |
| Time | 2 s, then SIGKILL | the app |
| Memory, Linux | 256 MiB (`RLIMIT_DATA`) | the kernel |
| Memory, macOS | 256 MiB of resident size, looked at after 100 ms and then every 50 ms | the app, with `/bin/ps` |
| CPU, files, descriptors, core | 3 s, none written, 32, none | the child's own limits |
| At once | 2 children, one waiting job per block, blocks in view first | the app |
| Pictures on screen | 96 MiB together; one more shows its code and says why | the app |
| Pictures kept | 64 MiB with those on screen, least recently looked at first out | the app |

A block asks for its picture when its source, colours, size or display changes, and only while it is in view or one
window height from it. A vault lock drops every picture, waiting job, failure and remembered height.

**Known limits of the sizes.** A diagram more than about 5850 px wide at its own size (twice that on a high-density
display meets the 8192 px bound) has labels under 0.7 of their size inline. Three pictures of the largest shape may not
all fit in the 96 MiB of the screen: the third shows its code. A wide diagram is scrolled with the wheel or the trackpad
only, as long code lines are: there is no sideways scroll by keyboard.

macOS does not enforce a memory limit of the process, so there it is a sampled bound: a child can pass it between two
looks.

**Known limit: the graphics driver's descriptors.** A child gets the app's descriptors that are not close-on-exec.
Under software rendering (Xvfb, llvmpipe) these are `/dev/udmabuf` and `memfd:lp_dma_buf`, which may hold frame
buffers of the app; every other program the app starts gets them too. No socket and no file of the app's is among them
(a Linux test holds that for the files and sockets Rust opens). Hardware drivers were not looked at.

## Composer menus (FUG-579)

`/word` at the start of the prompt or after a space opens the host's command menu (`ComposerService.GetCommandMenu`: rows,
order, groups, reasons and the note are the host's). `@word` browses a folder (`@dir/`) or searches the root (a bare
word). A pick only fills the prompt.

- What a key or an answer does is pure: `fugue-store/src/command_text.rs` (the word at the caret, byte offsets),
  `command_menu.rs` (open, stale, keys) and `command_rows.rs` (rows).
- The composer takes Up, Down, Home, End, Tab, Enter and Escape in the capture phase, before the field
  (`composer_command.rs`). While the input method composes, the menu takes no key and does not change.
- Until the answer for the current query is there, the previous rows stay drawn but cannot be picked, and Enter does not
  send. A menu with only words ("No matching files") leaves every key but Escape to the field.
- It stands over the composer's box in line with the `/` or `@`, under the box without room, inside the window, grows
  out of the sign in 160 ms and shrinks back in 120 ms (a fade only under reduced motion).
- `/` rows are two columns, command and description, with the reason of a disabled command kept; `@` rows are the file
  or folder icon, the name and the dimmed path after it.

## Composer panels (FUG-607)

Everything that opens from the composer is one kind of surface: no border, a fill one step above the box
(`panel_fill`), a 14 px radius with 8 px rows inside, a soft shadow, grown from the control that opened it and shrunk
back into it (`popout.rs`). The rows, tabs, text actions, the filter and the split bar are `ui-kit/src/panel.rs`.

- **Model.** Vendor tabs, the host's main models, "More models" (the rest and "Custom model…"; open already when the
  model in use is there) and the effort pinned at the bottom. There is no search box: typing filters every row, and the
  text shows beside the tabs with a way to clear it. The filter is a real text input, so an input method composes into
  it.
- **Effort.** A stepped slider (`ui-kit/src/step_slider.rs`, on the base slider), one stop per level the host offers,
  with the level's name and a line about it. Tab reaches it and the arrows move it; a drag picks when let go. The
  host's read-only reason stays under it.
- **Permission mode.** Icon, name and, only for a mode whose meaning is known from the code or the host (the vendor's
  default, `plan`, Codex's two sandbox presets, a mode the host says approves by itself), a line about it. A mode that
  approves by itself has the warning colour.
- **Context.** The share used, the tokens of the window, a bar cut by category with the auto-compact point marked, and
  the legend in the bar's order with each count, so colour is not the only cue. Deferred, free and reserved room are in
  the legend with a hollow mark and not in the bar.
- **MCP.** Servers that need the user come first with "Sign in" or "Retry", then the connected ones and the ones that
  are off, a line each with a switch. A row under the pointer, or holding the keyboard, also shows a quiet action:
  "Turn off" on a server that needs the user, "Reconnect" on a connected one. Tab reaches them. The sign-in block is
  unchanged.
- **History and templates.** Tabs and the filter on one line; a pick fills the field and sends nothing; "Save prompt as
  template" is the last row.

## Subagent and team pills (FUG-608)

The pills stand in the composer's quiet row, after the permission mode and MCP: subagents, then the team. Each is a chip
of that row (28 px, no border): the lead's mark, up to three run or member avatars with their status dots, one more circle
with the count of the rest (`+99` at most) and, while something is at work, three hopping dots. The circle never flies; it
fades with the dots while the card opens. The tooltip and the accessible name carry the full counts. A session with no runs
and no team has no pill. The code is `composer_pills.rs` (the place in the row), `subagents_header.rs` (the drawing) and
`card_shell.rs` (the chip and the card).

In a narrow slot, this gives way, in order, as far as needed (`composer_pills.rs::fit`, from about widths):

1. run or member avatars, down to one on each pill, while the model's name would be cut;
2. then, only while the model chip would keep under 40 px: the team pill when both pills are there (the lead's row in the
   sidebar opens the same card);
3. the MCP chip;
4. the permission mode;
5. the hopping dots (the status dots stay).

The model, the context ring and one avatar on a pill always stay, and so does the chip or pill whose panel or card is open.
The row keeps its height.

### A slot for each run (FUG-712)

A press on a run, in the card or in a slot's list, shows it in a Subagents slot as before. Ctrl+press (Cmd on macOS), or
the button on the row, shown while the row is hovered or has the keyboard, opens it in a slot of its own. A run that is
on screen is never opened twice in a window: every way of opening goes to its slot, and reads it again if it did not
load. A plain press with several Subagents slots takes the last active one, of the same session first. A new slot
replaces no session, draft, run or the active slot; when the grid has no room a notice says so. Each slot has its own
run, scroll and folds; the list of runs is read once per session however many slots show it.

Two windows may each show the same run, as they may each show the same session: a window is its own view, and "never
twice" is a rule of one grid.

A run slot closes when its session is deleted. Its session is followed while the cap has room (`show_with_runs`) and is
never why a session is refused: when a window shows one more session than fits, the run slot closes and says so. A
session that only a run slot holds has no views; its pane's stores stay, as the slot draws through them. A closed slot
stops reading its run. Run slots are not saved: a restart brings the layout back as if they were closed.

The code is `fugue-app/src/subagent_slots.rs`, `fugue-store/src/{grid_runs.rs,subagents_followers.rs,shown_union.rs}`
and `ui-kit/src/new_slot.rs`.

## Attachments (FUG-580)

Files are added with the composer's "+" menu ("Add files"), by pasting, or by dropping them anywhere on a session slot or
the new-session view. Images and PDFs (by their name, and an image on the clipboard) are attached. They belong to the
draft key, like the typed text, and go with Send, Steer, Queue and the first prompt of a draft. They leave only when the
host accepts the write; a queued prompt's files go with its text, so cancelling the prompt drops them.

Anything else with a path, a folder included, is a chip too (FUG-704): an icon by its name, the name cut in the
middle, the size or "Folder", a remove button and the full path as its tooltip, in the same row and the same order as
the images. Only the path is sent, never the content, whatever the size: the host writes it into the prompt, quoted, one
on a line, and keeps it with the message. A path typed by hand stays text. A message of files alone can be sent. Like
images they are not kept across a restart. The sent message shows the same chips; a press copies the path
(`open_reference`, where the Code module will open it). Which paths go is `fugue-store/src/dropped_paths.rs`:

- At most 32 chips, and 64 KiB of names and paths together. A host that says nothing of `takes_file_references` (the Go host) would drop the references: the
  paths then go at the end of the text, one on a line.
- In that text a path with a space, a quote or other ASCII punctuation than `/ . _ - + , % = : @ ~` is in single quotes; one with a
  single quote is in double quotes with a backslash before `" \ $` and the backtick.
- A path that is not UTF-8, or has a control, bidi or zero-width character other than the two joiners (U+200C, U+200D),
  is left out and the composer says so.
- A plain path, not an `@` mention: a mention makes the CLI put the content in. The CLI reads mentions inside quotes too,
  so a path with `@"`, or with an `@` after anything but a letter, a digit or `/ . _ - + =`, is left out and said
  (`node_modules/@types` and `icon@2x.txt` go in).
- A path with nothing at it is left out and said. **On X11** GPUI 0.3.0 reads at most 4096 bytes of the drop list, so a
  big drop loses what is past them without a word, and a cut last path is caught only when nothing is at it: one that is
  cut where another file or folder is goes in as that. Wayland reads the whole list.
- Nothing can be sent while the files of a gesture are being looked at, off the UI thread, for 10 seconds at most: a
  dead mount never answers, and the composer then says so and throws a late answer away. A hung look keeps a background
  thread until the system gives up, so at most 2 are out at once; a further gesture with a path is refused and says to
  check the drive or restart. Image bytes off the clipboard touch no drive and are never refused.
- Naming a file gives no access to it: the vendor may still ask before it reads outside the workspace.
- Files looked at stay with the draft they were added to while it has a tray. A dialog choice answered when its
  composer no longer shows that draft (switched, released, vault locked) adds nothing, and the window says so.

- The host decides what is accepted (`ComposerService.CheckAttachments`, from names and sizes); a file is read only
  after that. A change of the draft's vendor asks again, and a refused file blocks Send until it is removed.
- A file is opened without blocking and only a regular file is read, up to the size the host judged
  (`fugue-store/src/attach_read.rs`). An image's thumbnail is decoded only after its header is within bounds.
- Linux: GPUI 0.3.0 does not read a file list from the clipboard, so files copied in a file manager cannot be pasted
  (drop or pick them). An image on the clipboard can. The dialog picks files only; a folder is added by dropping it.

## History, templates, Escape and drafts (FUG-581)

- ↑ and ↓ walk the session's earlier prompts while the box is empty or still holds the recalled one. They come from the
  loaded transcript rows; a locked vault or a cut text gives none. Ctrl+R (or "+", Prompt history) searches them and the
  prompt templates: four built in, plus up to 50 of the user's own.
- Escape, in order: closes what is open, lets a selection go, stops the running turn or the Send on its way, folds the
  expanded field. Once per press, only from the composer that has the focus, never while the input method composes.
- Stop for a Send (FUG-696, `composer_stop.rs`): offered once a Send of a live session is 400 ms out, in every window on
  the session (they share its composer), and labelled "Stop sending" while no turn runs. It stays for a Send given up on without an answer, or whose
  answer a lost connection took, until the session is seen running (and is not offered for that Send again), a Stop is taken, another
  write starts, or 140 s have passed since it first left. That covers, for a Send to a live session, the host's 120 s for one delivery, its
  10 s cap on the start snapshot before it, and a 10 s margin; the host does not report its own deadline, and a Send that
  resumes a session has the resume and the account check ahead of these. A start offers none. A Send that resumes a stopped
  session offers it once the session is ready again.
- A paste of 2,000 characters or 25 lines becomes a chip. Its text is appended to the prompt and counts toward the
  prompt limit (Electron attaches a file instead).
- Session drafts (50, 16,384 characters each) and templates are kept in `client/` under the data directory as 0600
  files, not encrypted, written 500 ms after a change and at quit. The demo never reads or writes them.

## Context usage, MCP and quota (FUG-581)

- The row under the box holds them (FUG-606): the MCP plug at the left, "Quota heavy" and the context ring at the
  right. The plug is alone while the servers are fine; with servers that need attention it takes the warning colour and
  their count. The ring is alone under 70 %, then it warns and shows the share. The full figures are in the tooltip and
  the accessible label. A vendor or session that cannot answer shows nothing.
- No polling. A read happens when the composer of a live session is drawn and does not have the value, when its panel
  is opened or retried, and after an MCP write. The context is also read again when a turn ends or the model changes.
  A failed read is not repeated until the user does something. An answer is matched by a ticket and the session id.
- Compact (FUG-687), at the foot of the context panel, sends the vendor's own `/compact` through the send path, marked
  `SendRequest.compaction`. `GetComposerState.compaction` says whether it is offered (a live session whose vendor lists
  the command) and why it cannot be pressed; the host asks the same rule again on the press
  (`core/crates/hostd/src/services/vendor/compaction.rs`). The input's text and files are no part of it
  (`fugue-store/src/composer_compact.rs`). The transcript's compaction rows show progress and result.
- Server names, category names and host errors are bounded in `fugue-hostlink/src/controls.rs` and drawn as plain,
  left-to-right text; the lists are capped at 64.
- MCP sign-in: the page opens only on a click, after its host is shown, and only if it is a public `https:` address
  (`fugue-store/src/login_urls.rs`, the check the Accounts sign-in uses). The pasted callback address is typed masked,
  redacted from `Debug`, sent once; the field is dropped on submit and when the panel closes.
- The quota warning is the host's `multi_agent_commands` for a session; a draft, which gets no list, uses Antigravity's
  three commands. It reads no quota.
- The limits chip (FUG-682, `composer_limits.rs`) shows the five-hour and weekly windows of the session's vendor from
  the accounts store, "5h 42%  7d 18%", and asks the host for nothing. It is quiet below 70% unless the host's status
  warns (`allowed_warning`, `rejected`), and gives way before any other chip: first to the fullest window alone, then
  entirely. A window whose reset has passed shows "–". Its panel has a bar and the reset time for every window.
  Windows a host sends without a length (Codex: `primary`, `secondary`) keep the vendor's names.
- Demo: the chips show made-up values; `FUGUE_DEMO_VENDOR=agy` shows the quota warning and no context or MCP, and
  `FUGUE_DEMO_CONTEXT=73` sets the share of the context used.
- Delivery states (FUG-684): "Waiting", "Not delivered", "Maybe not delivered" and "Cut off" stand with an icon in the
  action line under their message, and a waiting bubble is drawn quieter until it is taken. While the host names a
  control (`send_now_label`), a waiting message has "Send now" (`VendorService.SendWaitingNow`). Demo:
  `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1 FUGUE_DEMO_STATES=1`.
- Agent reports (FUG-677, `trow_report.rs`): the report a subagent handed back and a message of another agent are a quiet
  line each, "Subagent report", "Subagent message" or "Agent message" with the sender, closed until pressed. The text is
  read when the line opens (up to 32 KiB shown, "Show full output" for the rest) and is plain. When the sender is a run
  of the session, "Open subagent" beside the line opens it in the Subagents slot. The row of a run that sent its report
  this way says "report sent as a message" and opens the run when pressed. A report that the locked vault did not let
  keep is a line that says so. Demo: `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1 FUGUE_DEMO_REPORTS=1`.
- **A pull request row** (FUG-717) takes the icon and colour of the request's present state from the sidebar's table,
  matched by address (host, owner, name, number) against the session's pull requests, which are read once, with
  `refresh`, for a shown session that has such a row, and again without it when the host says pull requests changed,
  when the sessions' topic opens again, and, if its answer had no states because the vault was locked, at the unlock.
  The host reads them again after a call of the session that may move one (`gh pr merge`, `close`, `reopen`, `ready`)
  and after its notice of a code change.
  Demo: `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1 FUGUE_DEMO_PULLS=1`.

## Layout of the code

A Cargo workspace (FUG-389, phase 0c of the GPUI migration). Every crate is under `crates/`; the binary keeps
its name, `fugue-desktop-gpui`, so `task run` and `measure.sh` work unchanged.

| Crate | Holds | May depend on (fugue crates) |
| --- | --- | --- |
| `ui-kit` | theme (the only place with colour values), fonts, the control helpers (`controls.rs`), shared widgets (island, pill) | none |
| `fugue-hostlink` | discovery, trust, transport, envelope and wire, allowlist, generated protobuf (`build.rs` with `protox`), the worker thread, host models; no GPUI | none |
| `fugue-store` | GPUI models: the sidebar's session tree and the transcript's rows (live, rows_model), the host-to-UI bridge, the synthetic transcript of the demo | `fugue-hostlink` |
| `fugue-docview` | how Markdown from a model, a tool or a file is drawn: code blocks, callouts, Mermaid diagrams, link and image policy | `fugue-store`, `ui-kit` |
| `fugue-modules/session` (package `fugue-module-session`) | views: transcript rows, composer, session tree view, transcript view | `fugue-store`, `ui-kit`, `fugue-docview` |
| `fugue-modules/accounts` (package `fugue-module-accounts`) | views: account cards, quota rows, sign-in block; the pure presentation rules (login chip, window labels, URL boundary) | `fugue-store`, `ui-kit` |
| `fugue-modules/settings` (package `fugue-module-settings`) | views: the Settings window's General, Workspaces and Host panes; the pure rules (Confirm, Save, editor sync, link pill) | `fugue-store`, `ui-kit` |
| `fugue-modules/code` (package `fugue-module-code`) | views: the Code slot (FUG-496): tabs, path line, the code and reading views | `fugue-store`, `ui-kit`, `fugue-docview` |
| `fugue-modules/database` (package `fugue-module-database`) | views: the Database sidebar's tree (FUG-529), the connection form and its test (FUG-530) | `fugue-store`, `ui-kit` |
| `fugue-modules/{files,tasks,workitems,memory,workspace,ssh,api,argocd}` | empty scaffolds (FUG-448); each `lib.rs` names the ticket that fills it | none yet |
| `fugue-native` | the host process (FUG-398): executable checks, login-shell PATH, start and supervise `fugue serve`, exit-code refusals, background marker, lock and lease; no GPUI | `fugue-hostlink` |
| `fugue-app` | frame (title bar, rail, sidebar, slot), windows, `main`, host start screens, perf, demo sample data | `fugue-modules/*`, `fugue-store`, `fugue-native`, `ui-kit` |

Rules, each pinned by `internal/arch/desktop_gpui_test.go` (Go, reads `Cargo.toml` and `.rs` as text, never runs
cargo; `task arch`):

1. Crate graph: fugue-to-fugue dependencies follow the table; no crate exists outside it; `fugue-modules/*` is a
   family, and a module never depends on another module or on `fugue-hostlink`.
2. `fugue-hostlink` has no `gpui`, `gpui-component`, `gpui-kit-assets` or `gpui_platform` dependency, in any section.
3. An RPC path (`/fugue.<name>.v1.`) appears only under `crates/fugue-hostlink/`.
4. Every `.rs` file has 400 lines or fewer.
5. Each crate's `lib.rs` or `main.rs` starts with a `//!` doc with `Purpose:`, `Owner:` and `Callers:` lines.
6. No colour value (`rgb(`, `rgba(`, `hsla(`, `Hsla {`, a `0x` hex inside a colour call) outside `crates/ui-kit/`.
   A view that needs a colour reads a named token from `Tokens`.
7. Every `TODO` names a `FUG-<n>` issue on the same line.
8. `[workspace.lints]` forbids `unsafe_code` and denies clippy `unwrap_used`, `expect_used`, `todo`,
   `unimplemented`, `dbg_macro`; every crate has `[lints] workspace = true` and nothing else. Tests may unwrap
   through `clippy.toml` (`allow-unwrap-in-tests`); any other exception is an `#[allow]` on the item with a reason.
9. `fugue-modules/*` never calls `Input::new`, `Button::new`, `Select::new`, `Textarea::new`, `.input_h(`, `.large()`,
   `.small()`, `.xsmall()` or `.with_size(`, never imports the Kit's `Input`, `Textarea`, `Button`, `Select` or
   `Sizable`, and never writes a numeric radius (`.rounded(px(8.0))`): controls come from the Kit helpers and radii
   from tokens (see "Controls"). The same holds for the Kit's own dialogs, menus and tabs (`.open_dialog(`,
   `.open_alert_dialog(`, `.context_menu(`, `Dialog`, `AlertDialog`, `PopupMenu`, `ContextMenuExt`, `Tab`, `TabBar`): use
   `open_dialog`, `ContextMenu` and `closable_tabs` of `ui-kit`. `ui-kit` and `fugue-app` are exempt.
10. `fugue-modules/*` and `fugue-app` never call gpui's file dialogs, reveal, open or clipboard: the `ui-kit` helpers hold
    the path checks and ask for the host's approval before a file opens (`desktop_gpui_os_test.go`).
11. No closure given to `canvas` calls `notify` while the window is drawn: GPUI asks for no frame for it. It defers
    the call, or makes it from an event handler (`desktop_gpui_canvas_test.go`).

If the view layer needs a type from the hostlink, `fugue-store` re-exports it (`LinkState`); modules never see
the hostlink. Where each old file went:

| Crate | Files |
| --- | --- |
| `ui-kit` | `theme.rs` (tokens and `apply`), `fonts.rs` (split out of the old `theme.rs`), `widgets.rs` (plus `island`, from the old `main.rs`, and `pill`, from the old `sidebar.rs`) |
| `fugue-hostlink` | `build.rs`, `src/{lib,allowlist,client,discovery,envelope,error,methods,model,pb,router,subscriptions,topics,transport,trust,wire,worker}.rs` (the old `src/hostlink/`) |
| `fugue-store` | `env.rs` (`env_flag` and `perf_enabled`, from the old `main.rs` and `perf.rs`), `items.rs` (old `transcript/model.rs`, the demo's items), `live.rs` (FUG-409: sends the reads, keeps the scroller in step), `rows_model.rs` and `rows_apply.rs` (FUG-409: the row projection's contract, no GPUI), `generator.rs`, `stream.rs`, `transcript.rs` (the model half of the old `transcript/view.rs`), `message_actions.rs` (FUG-551: the rules of the action line and the compaction timer, no GPUI), `transcript_actions.rs` (FUG-551: the copy and its 2 s task), `elapsed_ticker.rs` (FUG-551: the once-a-second clock of one timer), `demo_rows.rs` (FUG-551: the host-shaped demo, `FUGUE_DEMO_ROWS=1`; `demo_diagrams.rs` (FUG-701) is its `FUGUE_DEMO_DIAGRAMS=1` window, `FUGUE_DEMO_SKELETON=1` holds the drawings; `demo_reports.rs` (FUG-677) is its `FUGUE_DEMO_REPORTS=1` window; FUG-559: `FUGUE_DEMO_THOUGHT_TAIL=1` ends it on the streaming thought, so the tokens sit beside it), `diagram_model.rs` and `diagrams.rs` (FUG-701: what is drawn, waiting and kept), `live_turn.rs` and `row_motion.rs` (FUG-559: what the host says about a running turn, the anchor and the fade-in rules, no GPUI), `session_tree_model.rs` and `session_tree_rows.rs` (FUG-406; they replaced `sessions.rs` and `age.rs`), `store.rs` (old `host_ui.rs` and the state of `AppFrame`) |
| `fugue-docview` | `md_blocks.rs`, `fences.rs`, `code_copy.rs`, `links.rs`, `images.rs`, `alerts.rs` and `md_alert.rs` (FUG-559: alert and display-math blocks cut out of the prose, and the callout), `diagram_view.rs` and `diagram_viewer.rs` (FUG-701) |
| `fugue-modules/session` | `composer.rs`, `row*.rs` (the demo's flat items), `md_bridge.rs` (what the shared Markdown view asks of a transcript), `trow*.rs` (FUG-409: the host's rows; `trow_live.rs` is FUG-559: the words that wait for a turn's first row (FUG-711) and the token text; `trow_actions.rs` and `trow_elapsed.rs` are FUG-551: the action line and the timer label), `transcript_view.rs` (the render half of the old `transcript/view.rs` and the banner and message of `live.rs`), `session_tree_view.rs` and `tree_row.rs` (FUG-406; they replaced `session_list.rs`) |
| `fugue-app` | `main.rs` (window, theme toggle, env), `frame.rs` (`AppFrame`, from the old `main.rs`), `title_bar.rs`, `rail.rs`, `sidebar.rs` (the chrome half of the old file), `slot.rs`, `link_view.rs`, `perf.rs`, `sample_data.rs` (plus the demo session list) |

## Controls (FUG-401)

One scale for every input, button, select and search field, in `ui-kit` (`controls.rs`, tokens in `theme.rs`).
A module picks a size and a kind; it never types a height, a radius or a padding.

| Token | Value | Use |
| --- | --- | --- |
| `CONTROL_H` (`ControlSize::Default`) | 36 px, 12 px side padding, 13 px text | inputs, buttons, selects, search; anything the owner reads as a form control |
| `CONTROL_H_COMPACT` (`ControlSize::Compact`) | 30 px, 10 px side padding, 12 px text | dense places: title bar, rail, slot header, card header actions, inline row actions |
| `RADIUS_CONTROL` / `RADIUS_ROW` | 8 px | every control, and the Kit theme radius, so an unwrapped Kit component matches / a list row or small inset box |
| `RADIUS_CARD` / `RADIUS_ISLAND` | 12 px / 16 px | card in a slot / the slot itself |

Corners nest from the outside in: 16 island, 12 card, 8 control. A control in a 12 px card with 16 px padding is
further from the edge than the card's radius, so it keeps 8 px; rows and small inset boxes use `RADIUS_ROW` (8). The focus ring is the Kit's: a border and a faint halo in the theme `ring` colour,
set to the info blue (the macOS focus colour) instead of the foreground, so focus reads as a glow, not a box.
Controls that sit together share one size (the sidebar's New session and filter are both `Compact`; the sign-in
code and Submit are both `Default`). Button labels are drawn at the scale's text size (13 / 12 px), the same as the
input text; the Kit ignores a size set on the button, so `button` takes the label and sets it itself.
An input and a button next to each other (the sign-in code and Submit) are both `Default`, so they line up.
The caret of every input blinks every 500 ms and stops, visible, after 10 s without typing or moving (`theme.rs`):
each blink draws the window again, so a caret that never stops keeps an idle app at work (FUG-662).

![sign-in code, dark](shots/accounts-code-dark.png)
![sign-in code, light](shots/accounts-code-light.png)
![frame, dark](shots/controls-frame-dark.png)
![host screen, dark](shots/controls-host-dark.png)

Helpers (all take a `ControlSize`):

```rust
text_input(&Entity<InputState>, ControlSize) -> Input
search_input(&Entity<InputState>, ControlSize, &App) -> Input      // text_input plus a magnifier
select<D>(&Entity<SelectState<D>>, ControlSize) -> Select<D>
button(id, label, ButtonKind, ControlSize) -> Button               // then .icon(..) / .on_click(..)
textarea(&Entity<TextareaState>, ControlSize) -> Textarea          // text size only; it grows with its rows
icon_button(id, ButtonKind, Lucide, label, ControlSize, &App, on_click) -> Button   // square, tooltip is its name
// ButtonKind: Primary | Secondary | Ghost | Danger
```

## Virtual list (FUG-449)

`ui_kit::VirtualList` is the one list and tree for rows that scroll: Files, Work items, Memory, a Teams channel, the API
and Database trees. The Database sidebar uses it (FUG-529). It is an entity; a module keeps one per list:

```rust
let list = cx.new(|cx| VirtualList::new(|row, window, cx| draw(row), window, cx).sticky_headers());
list.update(cx, |list, cx| list.set_rows(rows, cx)); // ListRow::group / item(key).depth(n).expandable(open)
cx.subscribe(&list, |this, list, event: &ListEvent, cx| { /* Select, Activate, Toggle, Menu */ });
```

- The module owns the data, what is expanded and the selection. It hands over the flat rows it wants shown (a folded
  row's children left out), answers `Toggle` with new rows and calls `set_selected` for what it wants lit.
- The rows are known by key: selection and cursor stay on their row when rows reorder, the row at the top of the view
  stays there when rows come or go above it, and a cursor whose row goes moves to the nearest one that remains.
- The list draws indent, chevron, hover, selection (an accent tint while it has the focus, grey elsewhere) and the
  cursor ring; the caller draws the content, looked up by `row.key`. `surface` names the colour the list stands on, for
  the sticky header.
- Keys, only while the list itself has the focus: Up/Down or K/J, PageUp/PageDown, Home/End, Left (fold, else parent),
  Right (unfold, else first child), Enter or Space. A key with a modifier is left alone, except Enter, whose modifiers
  go to the module (and a click's do too).
- A right click, the menu key or Shift+F10 sends `Menu` with the row and where to hang it. A row is a hover group named
  by its key, and `RowState::cursor` says that the keyboard is on it, so a row's own button can show for both.
- `ListRow::spoken` gives a row a name for a screen reader: it is then a tree item with its selected and open states.
  `selects_only` leaves the hand pointer off a row whose press only chooses it.
- Engine: gpui's `list`, which builds only the rows it draws and measures their heights then. The Kit's `virtual_list`
  needs every height up front, and its `List` and `Tree` bring their own selection and rows of one height.
- The rules are pure (`list_model.rs`, tests in `list_model_tests.rs`).

Limits: the scrollbar counts a row that was never drawn as one line high, so its thumb is a guess where rows are taller
and settles as they are drawn; no multiple selection, drag or rename; the list itself has no role for a screen reader, and a row only when it was given `spoken`. `set_rows` walks all the
rows, so call it when the data changes, not each frame. The sidebar's session tree still has its own list
(`session_tree_view.rs`); moving it would replace its key diff, list sync, key handling and row chrome (`tree_row.rs`).

## Data grid (FUG-453)

`ui_kit::DataGrid` is the one grid for tabular data: SQL results and table data first, later the ArgoCD service table
and the API key-value tables. It names no module. A module keeps its rows in an entity that implements `GridSource`
(sizes, column heads, one cell at a time as borrowed text with a tone and a cut mark, a status) and keeps one
`DataGrid` over it; the head comment of `ui-kit/src/data_grid.rs` has the ten lines of it.

- Rows and columns are both virtual: a frame asks the source only for the cells in view. Down, the place is kept in
  `f64`, so single pixels still scroll at millions of rows. `FUGUE_DEMO=1 FUGUE_DEMO_GRID=rows` shows 50,000 by 100
  (`fugue-app/src/data_grid_demo.rs`; also `more`, `loading`, `empty`, `failed`, `narrow`, `long`, and `list`, the
  virtual list over the same rows).
- The header and the column of row numbers stay. Column widths start from the header and the first 50 rows (64 to
  360 px; later pages of those rows only widen, never under a held pointer or just after a press, and the first column
  in view stays where it is), are dragged at the header's edge and fitted by a double press (up to 640 px). Digits of
  numbers are measured tabular, as drawn; of the values with characters the font lacks (Chinese, emoji) only the few
  that promise to be widest are shaped. Appended rows keep widths, place and selection. A new `generation()` starts over;
  widths the user set stay if the column names are the same. A new text size keeps the rows and columns in view.
- A column with `numeric` set has its values and header at the right and its sort mark at the left. The mark shows on
  the sorted column, and on others under the pointer or with the keyboard on the column; its room is always kept.
- Selection: a cell, a range by drag or Shift, rows by their numbers, columns by their headers (the sort mark is a
  separate target), all by the corner or Ctrl/Cmd+A. A drag past the edge scrolls; it ends on the release, when the
  window or the grid loses the focus, and when the grid is no longer painted.
- Keys are listed in the head comment. With columns selected, Alt+Left and Alt+Right narrow and widen them and
  Alt+Enter fits them. A module may also `set_selection`, `reveal` a row or column, and `fit` a column. A selection is
  a kind (cells, rows, columns, all) and a rectangle; setting what `selected()` gives changes nothing. It is taken with
  the next frame or notice of the source, so it may be set in the same update that adds or replaces rows. `fit` reads
  the source: not inside an update of it.
- The grid tells (`GridEvent`) and does nothing itself: activate, copy (a rectangle; the module writes the text),
  menu, near the end (once per number of rows, again after a failed load), sort, selection changed.
- A cell is one line of untrusted text (`data_grid_text.rs`): line breaks and tabs as marks, a space of another width
  as an open box, control, bidi and invisible characters as their code points (joiners, selectors and tags only where
  they build an emoji, join or part letters of a script that does so, or pick the form of a Han or Mongolian letter;
  after Latin, Greek, Cyrillic, Han, Kana or Hangul a joiner is a code). At most 300 characters are read and 300
  written. NULL and empty are words in a bordered pill, so the text "NULL" is not mistaken for them, and are said as "null value" and "empty value". Tones are
  the roles of `Tokens::cell`; their contrast is tested in both themes.
- States: loading and failed without rows, empty, and with rows on show: a line that stays in view (`Loading`,
  `Failed`), or a line after the last row for a further page (`LoadingMore`, `FailedMore`). A failure has the module's
  retry control from `retry_slot`, and its message is written as a cell's text. Each has a role and a label.
  With no rows the sideways scrollbar (and Left and Right) still reaches every header.
- A grid made exactly as tall as its header and rows must add the strip where the sideways scrollbar lies.
- A screen reader gets a grid with rows, row and column headers and cells, the counts of the whole result, and the
  focused cell as the active descendant. Nothing moves on scroll, resize or selection.

Why not the Kit's `DataTable`: it selects one column at a time, cannot copy a whole row or column selection, and has no
Ctrl/Cmd jumps. The grid draws with its own element, which learns its size and builds the rows and cells in view in one
pass.

Not in it: cell editing, filters, paging buttons, export, a cell viewer.

## Text size (FUG-572)

`Ctrl/Cmd` with `+` (or `=`), `-` and `0` zoom in, zoom out and go back to 100 percent; the macOS View menu and the
Command Palette have the same three. The steps are 80, 90, 100, 110, 125, 150, 175 and 200 percent. The size is stored as
`ui_scale` in the desktop preferences (Electron's stored steps are a subset) and applies to every window, at launch and on
change. It applies at once; the write follows, and a document this client may not write still zooms for the session.

One mechanism scales everything. A size is written in design pixels and drawn through `ui_kit::px`, which multiplies by the
scale in force; `theme.font_size` is scaled with it, so the rem helpers (`p_2`, `gap_1`) and the Kit's components follow.
`ui_kit::screen_px` is for window geometry, which does not zoom. Measured values (bounds, pointer positions) are screen
pixels already: never pass one to `ui_kit::px`. `task arch` refuses gpui's `px` in the modules and the app.

A view whose content may not fit a short slot uses `centered_scroll` (or scrolls): `justify_center` cuts both ends. Lists
that keep measured row heights must measure again when the theme's size changes.

Not scaled: 1 px hairlines written with the gpui helpers, the Kit's scrollbar and its window control buttons, and the
minimum size of a main window (960 x 600 screen pixels: zoomed, it would be wider than many screens).

## Screenshots (FUG-428)

`FUGUE_SHOTS_DIR=<dir> cargo run -p fugue-app --features shots` draws the Settings panes offscreen (no window, no Screen Recording
permission) over sample stores and writes `settings-<scene>-<dark|light>.png`. The values in them are made up. The code is
`fugue-app/src/shots.rs` and `fugue-store/src/shots.rs`, both compiled only with the feature.

![settings general, dark](shots/settings-general-dark.png)
![settings workspaces, light](shots/settings-workspaces-policy-light.png)

## How to add a module

`crates/fugue-modules/accounts` (FUG-390) is the template: copy it. A module is a vertical slice through four
crates, and the steps go in this order. Names below are the Accounts ones.

1. **The wire, in `fugue-hostlink`.** Add the proto to `build.rs` and `pb.rs`. Write `src/<module>.rs` with the plain
   values the UI receives (`Account`), their mapping from protobuf and from the topic JSON, the typed calls on
   `HostClient`, and an update enum (`AccountsUpdate`). Write `src/<module>_link.rs` with the command enum
   (`AccountsCommand`), `follow_topics` (adds the module's topics to the subscription manager) and `dispatch` (runs a
   command on its own task and sends the answer). Add one variant to `Command` and to `Update` in `lib.rs`, and one
   line each in `worker.rs` (`follow_topics` after connect, `dispatch` in the command loop). A call that fails is
   reduced to a code (`RpcFailure`); the host's message is never kept.
2. **The allowlist row.** Every RPC the module calls needs a path constant, a typed descriptor in `methods.rs` and
   one row in `ROWS` in `allowlist.rs` (a slice, so a new row changes nothing else): `row(PATH, CallKind::Unary, bytes)`,
   one per line. The row must name a method the `.proto` files declare, with the kind the proto gives it (unary or
   server stream): the Go structure test (`internal/arch/gpui_allowlist_test.go`) checks path and kind against `proto/`
   and nothing else, so the cap is yours to choose. Keep it tight (the most the request can carry, plus framing); the
   host's own read cap is the upper bound, never a default. A Rust unit test in `allowlist_tests.rs` pins the caps
   (`the_accounts_caps_are_pinned`: add yours). A write RPC gets its own row. Do not list a method the module does not call. The phase 3 wiring (FUG-447) lists the read rows of
   tasks, workitems and memory ahead of their modules; a module ticket adds its mutating rows.
   The module's proto must also be compiled: add it to `PROTOS` in `build.rs` and a module to `pb.rs` if it is not there.
3. **The topic.** `topics.rs` already names the host's topics. The module follows one by adding a `Handler` in its
   `follow_topics`; a snapshot carries the whole state, so a dropped message only needs the topic read again.
4. **The store, in `fugue-store`.** `AccountsState` (`accounts_model.rs`) holds the state and every transition on it as
   plain methods with unit tests; it has no GPUI. `AccountsStore` (`accounts.rs`) is the `Entity` around it: it sends
   commands to the link, folds `AccountsUpdate`s in (`apply`), emits `AccountsEvent`s for what a view must react to
   besides a redraw, and words failures (`accounts_errors.rs`). `SessionStore::apply` hands the module's updates to it,
   and `SessionStore::accounts()` gives the frame the entity. Re-export what the view needs from `lib.rs`; a module
   never depends on the hostlink.
5. **The view, in `fugue-modules/<name>`.** A new crate named `fugue-module-<name>` with `[lints] workspace = true`, depending
   on `fugue-store` and `ui-kit` only. `AccountsView` observes the store (`cx.observe`), reads `state()` in
   `render` and calls the store from click handlers. Pure presentation rules (the login chip and its precedence,
   window labels, tooltips, wording) are plain functions with unit tests next to the view. Use Kit widgets (buttons
   and fields through the control helpers, `Tag` through `pill`, `Progress` through `gauge`); a colour comes from `Tokens`, and a token that is
   missing is added in `ui-kit/src/theme.rs`, never written in the module.
6. **The rail entry.** The crate, its `SlotKind`, rail item, offer, header title and palette command are there already
   for the modules scaffolded by FUG-448. Add the crate to `[workspace.dependencies]` (left out until
   it is used, or cargo warns on every build) and to `fugue-app`'s dependencies; add its kind to `has_view` in
   `modules.rs`; give it an arm in `slot_body` (`slot_content.rs`) and call the view's `opened` in `open_with`
   (`frame.rs`). A module with a sidebar gets its arm in `render_sidebar` and its
   section in `Section::has_view`. The module's own header buttons go in
   `SlotHeader::extra`.
7. **The structure rules** (all enforced by `task arch`): the crate graph above (a module never depends on another module or
   on the hostlink); no RPC path outside the hostlink; `.rs` files of 400 lines or fewer (put long tests in a
   `*_tests.rs` next to the file with `#[path]`); a `//!` doc with `Purpose:`, `Owner:` and `Callers:` in `lib.rs`; no
   colour value outside the kit; every `TODO` names a `FUG-<n>`; the workspace lints. Add the new crate to `Callers:` of
   the crates it uses. Tests are for logic only: no UI tests and no golden images. A UI task attaches screenshots
   (light and dark) to its Linear issue.
8. **A secret** (a login code, a password) is a typed value without `Debug` or `Clone` that is overwritten when dropped
   (`LoginCode`). It is built from the input's text and trimmed in place, moves view to store to link, and is moved
   into the request, which is overwritten when the call ends (also if the task is dropped). It is never logged and
   never kept by the store. The view empties its masked field only when the store says the code is spent
   (`AccountsEvent::CodeAccepted`), because after a transient failure the same text is retried under the same command
   id. Copies that remain and are out of the module's reach: the Kit input's text and its per-keystroke transient
   buffers, the encoded request bytes on the transport and the HTTP/2 buffers. They are freed, not overwritten.

`measure.sh` stays at the workspace root and runs the app and reads PSS and CPU from `/proc`.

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
Measurements is about 85 MiB (this build). They differ and the reason is not known: timing and build differ,
but I did not measure which one accounts for the gap.

For comparison, Electron's shell measured about 209 MiB PSS with no window open. This frame is static and
tiny, so the number says what GPUI costs at rest, not what a full client will cost.

About 1 MiB of the binary is `AllAssets` (the whole Lucide set). The default `Assets` embeds only the 101
icons the Kit itself draws, and the frame needs 25 others.

## What was hard / what GPUI Kit lacked

What was easy:

- The Kit's `TitleBar` already does client-side decoration on Linux: window move, double click to maximise,
  min/max/close buttons that follow the desktop's button layout, and it hides them when the compositor draws
  its own title bar. `window_border()` adds the resize hit zones. This is a lot of platform work for free.
  The Kit's `Root` already draws that border, so no crate calls it (FUG-610: a second one stops every mouse move under
  client-side decorations, and no drag selects; `window_border_tests.rs` checks this).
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
  Electron's left-aligned "New session" button is an icon beside the filter here.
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
- The rail draws only the items that open a module (FUG-573), so it has fewer icons than the Electron goldens.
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
  spike cheap; it is not in the crates.io docs.
- `TextView::markdown`: Markdown parse on a background task, cached per element id, incremental append for
  streamed text, tables, lists, inline code, links and tree-sitter code highlighting (the grammars are Cargo
  features of `gpui-component`, but for bash and YAML; `ui-kit` puts its own bounded highlighter in the Kit's place, FUG-705).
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
All numbers below come from that real Wayland session (not Xvfb, not lavapipe), via `measure.sh`, in a clean
run on 2026-12-17 at 16:45: window visible, load average about 2 to 3.
The window must stay visible: GNOME stops frame callbacks for a covered window. `perf.rs` treats every gap over
one second as a stall: it counts them, sums them, and keeps them out of the percentiles. Each 5 s report
and the final line print `stalls`, `stalled_s` and `longest_stall_ms`; a thread also prints `open_gap_ms`
each second while a gap is still open.

| Metric (Electron budget, desktop-shell section 7) | Result | Budget |
| --- | --- | --- |
| Time from `main` to the first paint call (excludes exec and dynamic loading; Markdown rows may still be parsing), 10,000 items (3 launches) | 235 / 364 / 249 ms | <= 500 ms |
| Total PSS, idle, 10,000 items | 85.0 MiB | n/a |
| Total PSS, streaming 5 min with the item count held at 10,000 (`FUGUE_STREAM_CAP=1`) | 92.5 MiB at the start, 94.4 MiB at the end | flat |
| Frame interval, streaming 5 min (18,293 frames, about 305 s at 60 fps) | p50 16.7 ms, p95 17.6 ms, longest 34.4 ms | 60 fps |
| Stalls (gaps over 1 s), same 5 min run | 0 | 0 |
| Frame interval, fast auto-scroll, 60 s (3,286 frames) | p50 16.7 ms, p95 18.9 ms, longest 30.8 ms; 0 stalls | 60 fps |
| CPU, idle | 0.03% of one core | <= 1% |
| CPU while streaming / while auto-scrolling (for headroom) | 25.8% / 32.7% of one core | n/a |

Notes on reading these:

- A frame interval is the time between two painted frames, so it is vsync-capped intervals between painted
  frames, excluding gaps over 1 s, which are reported separately as stalls. It does not show how much
  headroom a frame has; the CPU rows are the headroom.
- Earlier runs: runs with a covered window or a loaded machine (load average 7 to 9) showed stalls of up to
  58 s and about 25 fps. Those went away once the window stayed visible, which points to the compositor
  withholding frames from a covered window. The 635 ms hitch seen in an earlier run did not recur.
- The streaming run was repeated with the cap on so item count is constant: that is what makes the PSS a
  leak test. The default run (no cap) grows without bound, about 1,200 items per minute; `FUGUE_STREAM_CAP=1`
  holds it at 10,000.
- An earlier idle run showed 1.13% CPU because the mouse was over the window; with the window left alone the
  process makes no frames and uses 0 ticks in 40 s.
- Auto-scroll sweeps rows 1,500 to 8,500 at one row per 16 ms (about 60 rows, roughly 6,000 px, per second), so it is a fast
  scroll through unmeasured rows, not a trackpad replay.
- Not measured: scrolling with a real wheel or trackpad, resize while streaming, a second window, a
  Vulkan-less machine.

## ES-E01 full load (FUG-432)

The budget (desktop-shell section 7, ES-E01): at most 1 GB total PSS of every app process (`/proc/<pid>/smaps_rollup`),
60 fps while streaming and scrolling, idle CPU at most 1% of one core, first window at most 500 ms with a 10,000-item
session. The figure of record is taken on the owner's Ubuntu Wayland session, scale 1.25, window visible.

**Full load** is `FUGUE_DEMO=1 FUGUE_LOAD=full` (demo only; `fugue-app/src/load.rs`):

- 2 windows, each a full 3x2 slot grid: 3 Session slots, Inbox, Accounts, Vault. That is 6 sessions, the follow cap of the app.
- 1 transcript of 10,000 items streaming (`load-s1`, with `FUGUE_STREAM_CAP=1` so the count stays constant). The other five
  sessions hold 1,000 quiet items each.
- 1 large diff open: `load-s2` ends in a 2,000-line diff row.
- 1 terminal running: **not applicable yet** (the terminal is phase 3). This is not zero.

How it was reached: a real `fugue serve` cannot stream 10,000 items without a vendor CLI and a seeded store (the fake vendors
are Go test fixtures only), so the client runs in demo mode, the same path as the spike numbers above. The demo client opens
no host link, so `measure_full.sh` starts a real `fugue serve` in a scratch data directory as a reference process and adds its
PSS as the host. That host is at rest (no session followed), so the total is a floor for the host's share, not a measurement
of a host serving six sessions.

`measure_full.sh` prints the machine configuration, PSS of the client and the host (and any descendant of the client) at the
start and after 5 minutes of streaming, CPU while streaming, the first-paint line of each window and the last
`FUGUE_PERF` report of each window (lines end in `win=0` for the main window and `win=1` for the second), and then relaunches the same state with
streaming off for idle CPU and PSS. `MEASURE_ONLY_DISPLAY=:NN` makes it refuse any other display, or a set `WAYLAND_DISPLAY`.

**Proxy numbers: Xvfb + lavapipe (software rendering), not the figure of record.** Display `:96`, Mesa lavapipe, scratch
`HOME`, release build, 3 full runs. Frame pacing here is not meaningful: the frames are drawn by the CPU (130% of a core), so
the 48 ms intervals say nothing about a GPU. Idle CPU is also inflated by software rendering.

| Machine | |
| --- | --- |
| CPU | 12th Gen Intel Core i5-1235U (12 threads) |
| RAM | 30.5 GiB |
| Kernel | 7.0.0-48-generic |
| Session | Xvfb `:96` (X11, no compositor); `XDG_SESSION_TYPE` was inherited as `wayland` but no Wayland display was reachable; scale 1.0 |
| Renderer | lavapipe (`VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`); the app does not print its renderer and `vulkaninfo` is not installed |

| Run | PSS start: client / host / total (MiB) | PSS after 5 min: client / host / total (MiB) | CPU streaming | Frames (p50 / p95 / max; last report line of either window) | Idle: PSS total, CPU | First paint |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 251.7 / 38.7 / 290.4 | 258.7 / 39.0 / 297.7 | 131.9% | 48.0 / 53.3 / 54.0 ms | 284.9 MiB, 1.43% | 285.7 ms |
| 2 | 251.3 / 39.3 / 290.6 | 258.2 / 39.4 / 297.6 | 130.8% | 48.0 / 52.7 / 53.8 ms | 285.6 MiB, 1.33% | 294.2 ms |
| 3 | 251.8 / 38.7 / 290.5 | 258.8 / 39.0 / 297.8 | 130.9% | 47.9 / 51.7 / 57.3 ms | 285.4 MiB, 1.33% | 276.4 ms |

- Against the 1 GB budget: **pass on the proxy only**, about 298 MiB total after 5 minutes (29% of 1,024 MiB), with the
  host at rest (nothing followed, so its share is a floor), no terminal (not ported yet) and software rendering (so the GPU
  side of a real run is not in it). The client alone was 258 MiB.
- PSS rose about 7 MiB over the 5 minutes with the item count held. It was not investigated: the real run and a longer
  one say whether it is a trend.
- Stalls (gaps over 1 s): the main window (`win=0`) had 0 in runs 1 to 3 and in the per-window run below. On the proxy the
  second window sits exactly over the first (Xvfb has no window manager, so there is no cascade), is fully covered, and
  gets no frame callbacks after its first paint: its report reads `n=0`, `stalls=11`, `stalled_s=300.1` in the per-window run.
  That is the covered-window effect described above, not a rendering fault, and it means the proxy never repainted the second
  window while streaming (its sessions are quiet, so the cost it adds is its memory, which is counted). On the real desktop keep
  both windows at least partly visible.
- Per-window run with the final script (display `:96`, same load): PSS 252.0 / 38.8 / 290.8 MiB at the start and
  259.0 / 39.0 / 298.0 MiB after 5 minutes (client / host / total), streaming CPU 130.9%, idle 286.4 MiB and 1.43% CPU.
  `win=0` last report: p50 48.0 ms, p95 50.6 ms, max 55.7 ms, 0 stalls. First paint: 273.0 ms (`win=0`) and 1,102.8 ms
  (`win=1`, which the app opens one second after the first).
- Idle CPU 1.3 to 1.4% is over the 1% line on the proxy; the spike measured 0.03% on the real GPU session, so this needs the
  real run before anyone reads it as a miss.
- Time to the first paint of the first window, 276 to 294 ms, is under 500 ms, but it excludes the second window and is a
  proxy figure too.
- Screenshots of the state, both windows: `shots/full-load-dark.png`, `shots/full-load-light.png`.

![full load, dark](shots/full-load-dark.png)
![full load, light](shots/full-load-light.png)

**Owner's real-screen run (figure of record):** _pending_ (Ubuntu Wayland, scale 1.25, window visible).

```sh
cd desktop-gpui && cargo build --release && (cd .. && go build -o bin/fugue ./cmd/fugue) && ./measure_full.sh
```

## Vietnamese IME

I cannot drive a real IME on GNOME Wayland; the results in the checklist below are the owner's, tested by hand.
What the source says (gpui 0.3.0,
`gpui-base` 1.2.0, `gpui_platform_linux` 0.3.0):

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

Tested by hand by the owner on 2026-12-17 with IBus and the Unikey engine (`ibus-engine-unikey`, Telex), who
reported that typing works well. ibus-bamboo was not tested separately. Fcitx5 was not tested: it is not
installed or running on this machine.

| Case | Expected | IBus (Unikey) | Fcitx5 |
| --- | --- | --- | --- |
| Type `Tieesng Vieejt cos daaus` | "Tiếng Việt có dấu", no letters lost or doubled | pass | not tested |
| Type `nguwowif` | "người" | pass | not tested |
| Type `dduwowcj` | "được" | pass | not tested |
| Type `uwowcs` | "ước" | pass | not tested |
| Backspace while composing | removes the last composed key, the underline stays on the rest | pass | not tested |
| Mouse click elsewhere in the text while composing | the composition is committed, the caret moves to the click | pass | not tested |
| Move the cursor (arrow keys) inside composed text | composition commits, caret moves, no duplicated text | pass | not tested |
| Paste Vietnamese text (Ctrl+V) | pasted as is, no stray preedit | pass | not tested |
| Candidate / preedit popup position | next to the caret, follows it on new lines and when the composer grows | pass | not tested |
| Enter while composing | commits the preedit, does not send | pass | not tested |
| Enter after composing | sends; Shift+Enter adds a line | pass | not tested |

## What was hard or missing

- The Kit makes this spike cheap, but only if you find `MessageScroller`; neither the crates.io page nor the
  README mention it.
- Row height while Markdown parses: a row's `TextView` parses on a background task, so a row can show at
  one height and settle at another a frame later; the Kit's list absorbs it, but fast scrolling through
  unmeasured rows is where jumps would show. The auto-scroll run did not drop frames.
- Streamed Markdown only re-parses the appended text if each update extends the previous one, so the
  generator cuts replies on whole tokens.
- The composer was floating over a fixed 116 px reserve, which a composer of 8 lines outgrew; it now stands in the
  flow under the transcript (FUG-420), so the transcript gives up whatever height it takes.
- Tool-row expansion is keyed by item id; a list index is not stable once old items drop.
- Tree-sitter grammars are C libraries: each language adds to the build. Languages the generator does not
  emit are not enabled.
- JetBrains Mono ligatures turn `!=` into a single glyph; Electron's code font setting was not checked.
- No keyboard focus ring on the composer (the Kit textarea draws none when `appearance(false)`).

## Disabled icons, attention in Quick Open, whole rows (FUG-573)

- A disabled ghost button now looks disabled. `icon_button` puts the muted colour on the button (a custom variant with
  the ghost's washes), not on the icon, so the Kit's disabled style and loading spinner apply. An icon built with
  `lucide` has a colour of its own, so a button that can be disabled must not use it. The rail draws only the items that
  open a module.
- In Quick Open "needs you" and "failed" carry the sidebar's status dot and a medium weight besides their colour.
- `fg_subtle` is at least 4.5:1 on canvas, surface and the selected wash in both themes (lowest 4.56:1).
- The palette list is a whole number of rows tall.
- The launch callback opens the first window through `App::update`, so the demo draws with no session bus.

![frame, dark](shots/review-frame-dark.png)
![frame, light](shots/review-frame-light.png)
![Quick Open, dark](shots/review-quickopen-dark.png)
![Quick Open, light](shots/review-quickopen-light.png)
![Command Palette, dark](shots/review-palette-dark.png)
![Command Palette, light](shots/review-palette-light.png)
![Accounts refresh running, dark](shots/review-loading-dark.png)
![Accounts refresh running, light](shots/review-loading-light.png)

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

- Sidebar: the host's session tree (see "Session tree (FUG-406)" below).
- Transcript: since FUG-409 the host's row projection (see "Session transcript (FUG-409)" below). The app opens
  on the first session of the first workspace; click another to switch.
- Live: `Subscribe` on `vendor-sessions` (any journaled change reads the list again, bursts coalesced, activity
  ticks ignored) and on `transcript:<session>` and `transcript-delta:<session>` (FUG-409).
- States, in the main slot with a Retry where one helps: host not running (also looks again every 3 s),
  untrusted host (names the failed rule, "Nothing was sent to it"), version mismatch (names the host's
  versions), disconnected (connection lost and not yet back, or a first connection that failed; never shown as a
  normal end). A locked vault shows a banner over
  the transcript, "Unlock the vault to read this session.", and a message the vault holds back reads "Locked"; there is
  no unlock UI.
- Composer: stays, Send is disabled with the tooltip "Sending comes in a later step", Enter does nothing. No
  write RPC exists in the client and the transport allowlist would refuse one.

Row mapping: none in the client any more (FUG-409). The host sends rows and the client draws them; `map.rs` is gone.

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
screen and nothing is sent (`crates/fugue-hostlink/src/trust.rs`, `discovery.rs`):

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

`crates/fugue-hostlink/` (about 1,100 lines, no file over 250): HTTP/2 prior knowledge (h2c) over the unix socket with
`hyper`, speaking Connect with binary protobuf (`application/proto`; streams use `application/connect+proto`).
One connection, never reopened by itself. Server streams read 5-byte envelopes; the end-stream envelope is
JSON and its error is returned; a body that ends without it, or a dropped connection, is `Unavailable`, never a
clean end. A version mismatch is read from the `unsupported_version` error detail, as the Go client does. It
runs on its own thread with a current-thread tokio runtime and talks to the UI through two channels (commands unbounded, updates bounded to 1,024), so the UI
thread never waits on the socket. The subscription manager (`subscriptions.rs`) follows many topics over the
connection, one task each; the router (`router.rs`) keeps a cursor and a backoff per topic and outlives the
connection, so a topic resumes from its cursor after a Retry. A topic that ends is subscribed again from its
cursor with a pause that doubles from 500 ms up to 30 s (back to 500 ms after a message), and not at all after
`not_found` or `permission_denied`. A dropped live item, or a host `resync_required`, clears only that topic's
cursor and runs its resync (for a transcript, the tail is read again). The host's `Connect` error reaches
callers as a `HostError`: the status code, the public detail (code, `retry_after_seconds`) and nothing of the
message. `fugue-store` maps it to a failure (`failure.rs`, from `failureModel.ts`); the wording stays in the views. A unary answer and a stream envelope are each capped
at 32 MiB, and the send and header wait of a stream is timed out at 30 s.

RPCs used and the allowlist (`allowlist.rs`; anything else, or a request over its method's size cap, is
refused in the transport before a request is built). Each row keeps its kind and request cap; a typed
descriptor in `methods.rs` carries the path to a call, so no path string lives outside the hostlink. A module
adds its rows and descriptors, and `internal/arch` checks every row against the `proto/` files (same kind).

`ROWS` in `allowlist.rs` is the source of truth for the rows, their kinds and their caps; this README does not repeat them.

Host error messages are never logged. Nothing in the client logs data from the host; `FUGUE_PERF=1` prints only
counts and times.

## Link policy

Message text comes from a model or a tool, so a Markdown link or image in it is untrusted. Since FUG-409 the host owns
the policy: it reads each user and assistant message and lists every link target and image source with a verdict
(`annotations` of the item's row spec, `proto/fugue/transcript/v1/transcript.proto`). The client
(`crates/fugue-docview/src/links.rs`) only looks a destination up:

- A link is drawn and opens only when its destination, exactly as the Markdown parser yields it, is listed with
  `openable` set, and only when its scheme is `http`, `https` or `mailto` (checked again at the click). A miss is
  drawn as plain text, so a target the host could not read fails closed. The annotations belong to one revision of the
  text: a streaming text (from deltas) has none, so its links are plain text until the durable text arrives.
- Tooltip: hovering a link shows its real destination URL.
- Images: none is fetched or decoded. The client has no HTTP client and does not call `ReadLocalImage`, so every
  image source is refused, `allowed` or not (the connect-time address check the host asks for cannot be made here).
- A code change row's link opens only for an https URL to a public host (no credentials, no IP literal, no
  internal suffix), checked at the click.

## Tests

`cargo test --release`: 27 small unit tests, no window and no network, in line with "no UI tests; only tests
that lock structure". They cover the security rules only:

- `trust.rs` (`tempfile`): data directory at 0755, `host.json` as a symlink, at 0640, as a FIFO, at 64 KiB and
  64 KiB + 1, `dial_trusted` on a relative path, and a socket dialled from a 0700 directory but not a 0755 one.
- `discovery.rs`: relative or empty `SYNX_FUGUE_DATA_DIR`, `clean("/a/../b/./c")`.
- `envelope.rs`: an oversize length prefix refused from the header alone, an envelope split across chunks, two in
  one chunk, the flags.
- `wire.rs`: end-stream with an error, the `unsupported_version` detail, an end-stream that is not JSON.
- `allowlist_tests.rs`: a path listed under the other call kind is refused, an inexact path is refused, a request over
  its method's cap is refused and one at the cap passes.
- `router.rs`: the cursor per topic, a lower event never moves it back, a resync clears only its topic, the backoff.
- `subscriptions/tests.rs` (a scripted host, paused time): resume after the last sequence, resume on a new
  connection, per-topic resync, the backoff schedule, the stop codes.
- `fugue-store` `failure.rs`: every public code, the retry wait, the Connect fallbacks.
- `links.rs`: the scheme rule, and the inline-image rules (a PNG header claiming a huge canvas, GIF and WebP refused).
- `worker.rs`: a full update queue asks for a resync, a closed one stops.

## Known gaps

- A stream reset (RST_STREAM) by the host is treated as a lost connection, not as a failure of that one call
  (finer handling is not built).
- Live items are not queued without bound: the update queue holds 1,024, and when the UI falls behind a live
  item is dropped, the newest page is read again and the topic is subscribed again. The host's snapshot holds
  only open items, so a gap of more than `PAGE_LIMIT` (200) items while the UI falls behind is still not
  recovered until the session is selected again.
- The subscribe backoff ignores `retry_after`: a host that asks for a longer wait is still tried again on the
  500 ms to 30 s schedule.
- The update queue is one shared queue of 1,024; the drop and resync decisions are per topic, the budget is not.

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

# FUG-390: the Accounts module

The Accounts rail item opens "Accounts & Quota" in the main slot (the Session slot is unchanged; the rail item of
Sessions brings it back). It ports `desktop/src/renderer/modules/accounts/`: each vendor's card with one login chip
(precedence of DA-E23), `checked <age>`, the quota rows (a Kit `Progress` with a tick at the host's team gate, the
reset time in the row's tooltip) and the sign-in block. Refresh in the slot header runs `CheckAccounts`; opening the
pane checks every vendor when the newest check is older than a minute. The `quota` and `login` topics keep the cards
live. The module is the template: see "How to add a module".

Scratch host (fake vendor CLIs on a scratch data directory, throwaway vault; the real `~/.config/Fugue` and the real
vendor accounts are never touched): Claude signed in with a 5h window near its limit, Codex signed out, Antigravity
with two quota groups, one of them full (so the host pauses the account).

![accounts, dark](shots/accounts-dark.png)
![accounts, light](shots/accounts-light.png)
![sign-in running, dark](shots/accounts-signin-dark.png)
![the masked code field, dark](shots/accounts-code-dark.png)

- Allowlist rows (each with its own row in `allowlist.rs`, same kind as in `proto/`): reads `ListAccounts` (16)
  and `CheckAccounts` (64, it only probes the CLIs); writes `StartLogin` and `CancelLogin` (32) and `SubmitLoginCode`
  (1 KiB code plus ids and framing, 2048).
- A login code is typed into a masked Kit input and handed to the store on Submit as a `LoginCode`: no `Debug` text,
  no `Clone`, trimmed in place, overwritten when dropped, moved into the request, never logged and never drawn. The
  field is emptied when the host took the code or refused it for good, not before: a retry after a transient failure
  sends the same text under the same command id. Not overwritten, because they are outside the module's reach: the
  Kit input's text and per-keystroke transient, the encoded request on the transport and the HTTP/2 buffers.
- Links in the CLI output open through `cx.open_url` on a click, and only after the same public-`https:` check as
  Electron (`login_urls.rs`).

## Vault (FUG-400)

The second full module (`crates/fugue-modules/vault`), same pattern as Accounts. It has two views: the startup gate and
the vault slot.

![vault slot, dark](shots/vault-slot-dark.png)
![vault slot, light](shots/vault-slot-light.png)
![unlock, dark](shots/vault-unlock-dark.png)
![unlock, light](shots/vault-unlock-light.png)

- Allowlist rows, none above Electron's service-wide cap (vault 64 KiB, secrets 128 KiB), pinned in `allowlist_tests.rs`:
  `GetStatus` and `Lock` 16, `Setup`, `Unlock` and `UnlockWithRecovery` 64 KiB (they carry a secret, so they get the
  host's own read cap), `ListSecrets` and `DeleteSecret` 256, `PutSecret` 72 KiB (a 64 KiB value plus name,
  description and ids). The Go structure test checks path and kind. A request over its cap is worded "Too long", not as
  a rule of the passphrase.
- The gate: while there is a real host and the vault is not known to be unlocked, `AppFrame` draws the title bar and
  the gate and nothing else (`AppFrame::gated`), whatever the connection: while the link is down the gate's place
  shows the link-state screen, so a locked vault never shows the app. No rail, sidebar or slot is built, no module is
  asked to open (`open_module` returns), the title names no module, and the session store does not select a session,
  so the transcript is not read. The one exception is a failed status read while the last status the host gave was
  `unlocked` (`last_known`, set only by a successful read); a lock the host reported takes it away. A lock from
  elsewhere (the `vault` topic) takes the app back to the gate. Not gated: the link thread's own metadata reads
  (session and account lists, topics), which the host answers while locked.
- Answers can arrive out of order. A status is ordered by the host's own (incarnation, revision): within one
  incarnation a status whose revision is lower than the applied one is dropped, whatever call it answers; a status of
  another incarnation, and every failure, is taken only when its call (`VaultUpdate::seq`, a number taken when the
  call starts) is newer than every status applied so far. When the link comes back after being down the old answer is
  forgotten (`VaultState::reconnected`): the gate shows "checking" until the first read answers, and a failing read
  leaves it closed.
- A setup that succeeds without a key to show does not open the app: the gate says the key could not be shown.
- The `vault` topic is a signal: any message makes the link read `GetStatus` and `ListSecrets` again.
- Secrets (passphrase, recovery key typed to unlock, secret value) are a `SecretText`: no `Clone`, redacted `Debug`,
  overwritten when dropped, moved into the request, and the request is overwritten by a drop guard. The generated
  `Debug` of every message that carries one is replaced (`build.rs` `skip_debug`). The masked field is emptied when the
  call is sent; a failure asks for it again. The recovery key is the one secret the store holds, outside `VaultState`,
  until its panel closes; it is shown in a read-only field so it can be selected (Electron's `select-all`) and there is
  no copy button, as in Electron. The Kit's `TextView` is not used: it parses Markdown, which would change a key that
  holds `_` or `-` and builds parsed copies. A typed secret is read from the input's borrowed buffer straight into
  the `SecretText` (one copy, no intermediate string), and emptiness is read as a length. Remaining copies: the Kit
  input's text and transient buffers, the key's `SharedString` set into its field and the glyph layouts GPUI builds
  for it on each draw, the encoded request on the transport and the HTTP/2 buffers. They are freed, not overwritten.
  Focus leaves a secret field (`window.blur`) before its form is dropped or the gate clears it.
- The host's rules stay in the host. Kept as conveniences that send nothing: the two passphrase fields must agree, a
  button waits for its field, a secret's name is trimmed. Removed from Electron's set: the 8-character check and the
  64 KiB value check (the host answers `invalid_argument` and `secrets.value_too_large`).
- Differences from Electron: add, replace and delete are inline in the slot, not modal dialogs.

## Session tree (FUG-406)

![session tree, dark](shots/session-tree-dark.png)
![session tree, light](shots/session-tree-light.png)
![the filter finds a session older than the list shows, dark](shots/session-tree-filter-dark.png)
![a narrow sidebar, light](shots/session-tree-narrow-light.png)

The sidebar draws the host's own tree (`VendorService.ListSessionTree`, FUG-392) and orders, pages and filters
nothing itself: workspace, then its sessions, open and closed together, newest created first unless the view says
otherwise (a team lead with its
members under it). A session keeps its place when it closes (FUG-690): there is no closed group.

**What a row says (FUG-692).** A session with nothing going on, ready or closed, has no dot and no word for its state:
its second line is the age of its last activity (`2h`), and it looks like every other one, since it is resumed the same
way. A dot and words stand for what is going on: `running` with its activity, subagents in the background, `starting`,
`needs you`, `waiting`, and `failed`. The line keeps its height with nothing to say, so no row moves when a session
starts or stops. A session's icon stands in the column of the workspace's chevron and its title in that of the
workspace's folder; a lead's chevron takes the icon's place, and members stand one small step further in. To a screen
reader a row is a tree item with its title and second line, a lead also "Team lead" and whether it is open.

**What is listed (FUG-690, FUG-692).** The newest ten sessions, "Show more · N", and below that row the older ones that
are not idle, pinned (the selection and the slots) or failed in the last 7 days, still newest first. N is exactly the
number of hidden sessions; a press adds the ten newest hidden ones above the button (those listed below it already do
not count), and Enter puts the cursor on the first new row. While the app runs no event removes or moves a row: the client pins what it has listed below. A filter
searches every session by what its row says. The app opens on the first listed session at
work (running, needs you, waiting), else the first one, once every workspace has answered; a workspace that does not
answer is waited for 3 seconds, and the choice is then made among those that did.

**New session.** One row above the list: the filter, and a square button with the New session draft beside it. A
workspace's row has the same button at its end, for that workspace: shown on hover, with the cursor on the row and with
the focus on it. The name uses the whole width and gives way only while the button shows. It is off, and says why, for a
workspace with no source folder.

**The view (FUG-693).** The button beside the "Workspaces" header's `+` opens a menu that holds for every workspace:
**Sort by** Created (default), Last activity or Name, **Last activity** All (default), Today, 7 days or 30 days, and
"Reset to defaults". While something differs the button wears a dot, and its tooltip and label say what ("Sorted by
name, last 7 days"). The host orders, filters and pages; the choice is kept in the app's preferences (`sidebar_sort`,
`sidebar_activity`). Another order or filter starts every list at its first page. The activity filter never hides
what is at work or pinned, "Show more · N" counts only what it lets through, and a typed filter ignores it but keeps
the order. Each submenu's line says the choice in force. Under an activity filter Quick Open gives a workspace no
session count, for its list holds only what the filter lets through.

By last activity a session that is used goes up, but not under the pointer or the keyboard: the pointer holds the rows
in their places while it is over the list and has moved in the last minute, the keyboard for five seconds after its last
key in the list (the focus alone holds nothing), and a new row then stands after those above "Show more". The host's
order is taken when both have let go; the vault gate and a put-away sidebar end both. By name the lists start again when
the vault opens, for protected titles sort as untitled before that. Quick Open's search and the session the app opens on
do not depend on the view. "Today" begins at the person's midnight, and the lists are read again then.

![the view menu and its sort orders, light](shots/sidebar-view-light.png)
![a changed view named by the button, dark](shots/sidebar-view-dark.png)
![a narrow sidebar with a changed view, light](shots/sidebar-view-narrow-light.png)

A host that still folds closed sessions (the Go host, an older `fugue-hostd`) is not supported here: only its open
sessions are shown. There are no branch rows (FUG-685): a row's card names its branch and worktree folder, and branch
rows a host still sends have their sessions lifted out of them in the order it gave. Titles, states and status lines
are the host's, and the host reads its own clock for the age, so the tree is read again at most every 60 seconds besides
the topic signals. It replaced the flat list built from `ListSessions` (`sessions.rs`, `age.rs`, `session_list.rs`
are gone, and so is the `ListSessions` allowlist row: nothing calls it).

- Allowlist: `ListSessionTree`, unary, 64 KiB (pinned in `allowlist_tests.rs`; the request is a list of up to 256 ids, a
  256 byte query, a floor of the same size and a few scalars, so 64 KiB is far above it). `internal/arch` checks the row names a real proto method
  of that kind.
- Topics: `vendor-sessions` (an activity tick too: it is what changes "N in background"), `interaction` and
  `workspaces` are signals; the payload is never read. Each sends a snapshot first, so no extra first read is made (the three snapshots coalesce).
- Store (`session_tree_model.rs`, no GPUI, every rule a plain test):
  - Coalescing and settling: a signal starts a round (one tree per known workspace) when nothing is in flight; while a
    read is in flight it only marks the state dirty. When the last read has answered and the state is dirty, the next
    round waits 200 ms (a gpui timer in the store), so the host's activity ticks (up to 4 a second per running
    session) cost at most five rounds a second. The workspace list is read again only for a `workspaces` signal (and
    for the first read); every other signal reads the trees only. Typing in the filter is a trees signal. A new
    connection forgets what was in flight and reads nothing itself: the topics' snapshots are its first signals.
  - Rows are cached: the flat row list is rebuilt only when a read, a fold, the selection or the cursor changed it.
  - Ordering: each read takes a call number in the link (as the vault does); an answer is applied only when it is
    newer than the newest applied for the same target (the workspace list, or one workspace's tree). A failure also
    takes its number, so an older success cannot cover it, and it leaves the last tree on screen.
  - Selection is the session id, sent to the host as `pinned_session_ids` with the sessions shown in slots, so it is
    listed however old. A selection that is not listed reads the workspaces.
  - How far a list reaches (`session_tree_reach.rs`) is client state sent with every read: what "Show more" asked for
    until an answer brings it, the host's floor (`shown_floor`) and the ids listed below it, pinned with the selection
    (at most 256: the selection and slots, then the newest). It outlives a lost host, not the app. An answer that would
    take rows away (asked for before the list grew, or lacking a row below) is read again; a row below the next answer
    lacks too is gone.
  - Folding a workspace or team lead is client state by node key (the key is stable across reads, so a read
    does not unfold it). While a filter is typed the host's tree is shown fully open and no row can be folded.
- View (`session_tree_view.rs`, `tree_row.rs`): one flat row list from `TreeState::rows`, drawn in a scroll column
  (the same approach as before: the list is a few dozen rows until "Show more" or a filter asks for more). Keyboard,
  Tab goes from the filter to New session, the list and the workspaces' buttons. While the
  list has focus: up and down move a ringed cursor, left folds or goes to the parent, right unfolds or goes to the
  first child, Home and End jump, Enter opens a session, folds a workspace or, on "Show more", adds a page. The cursor is kept by
  row key, so a read does not move it.
- Not built, left as `TODO(FUG-406)` in `session_tree_view.rs`: the workspace menu, rename and the memory badge.
- Differences from Electron: no Cmd/Ctrl-click to open in a new slot (the app has one session slot), no tooltips,
  the filter is sent to the host rather than matched in the renderer.

## Session transcript (FUG-409)

![opened groups, a failed group and a compaction, dark](shots/transcript-rows-dark.png)
![opened groups, a failed group and a compaction, light](shots/transcript-rows-light.png)
![a step in progress, dark](shots/transcript-rows-running-dark.png)
![a step in progress, light](shots/transcript-rows-running-light.png)
![a reply being written, dark](shots/transcript-rows-streaming-dark.png)
![a reply being written, light](shots/transcript-rows-streaming-light.png)
![action line at rest and a running compaction with its timer, dark](shots/message-actions-dark.png)
![action line at rest and a running compaction with its timer, light](shots/message-actions-light.png)
![the message hovered, dark](shots/message-actions-hover-dark.png)
![the message hovered, light](shots/message-actions-hover-light.png)
![Copied, dark](shots/message-actions-copied-dark.png)
![Copied, light](shots/message-actions-copied-light.png)
![the copy button focused from the keyboard, dark](shots/message-actions-focus-dark.png)
![the copy button focused from the keyboard, light](shots/message-actions-focus-light.png)
![the time's tooltip, dark](shots/message-actions-tooltip-dark.png)
![the time's tooltip, light](shots/message-actions-tooltip-light.png)
![a long message the host cut, with Show more and a group with a failed call, dark](shots/rows-text-dark.png)
![a long message the host cut, with Show more and a group with a failed call, light](shots/rows-text-light.png)
![a running compaction with no activity line, and alert callouts, dark](shots/live-turn-alerts-dark.png)
![a running compaction with no activity line, and alert callouts, light](shots/live-turn-alerts-light.png)
![thinking tokens beside the thought at the tail, dark](shots/live-turn-thought-dark.png)
![thinking tokens beside the thought at the tail, light](shots/live-turn-thought-light.png)

The Session screen draws the host's row projection (`TranscriptService.TranscriptRows`, FUG-394 and FUG-397) and
classifies, groups, folds and words nothing itself. The flat `TranscriptPage` read, the client-side row mapping
(`map.rs`) and the flat-list merge are gone; the synthetic demo (`FUGUE_DEMO=1`) keeps its own items and rows
(`items.rs`, `row*.rs`).

- Allowlist: `TranscriptRows` and `TranscriptItem`, unary, 512 B and 1 KiB (pinned in `allowlist_tests.rs`);
  `TranscriptPage` is no longer listed. A rows answer is read under caps (6,000 rows, 12,000 items, 256 byte ids) in
  `fugue-hostlink/src/rows.rs`; a faulty answer is a protocol error.
- Message text (FUG-410): the item presentation of a user or assistant message carries its text
  (`TranscriptRowItem.message`: `text`, `truncated`, `omitted_bytes`, `text_deferred`, `locked`, `streaming` and the
  host's `note`, `show_more_label` and `placeholder`), so a message is drawn with no read. The host cuts each text at
  64 KiB and a response at 8 MiB of text (the newest items first); an item past the budget has `text_deferred` and
  its text is read by `TranscriptItem` when its row comes within 30 rows before and 60 after the first row in view
  (four reads at a time, once per revision; the same read refills a text dropped here from far off the view, the
  held text is bounded at 32 MiB). The one other read is "Show more" on a cut text: it reads that item and takes its
  whole text from the item's content (`rows.rs`, cut at 1 MiB), which a later window of the same revision does not
  replace. A locked message holds no text and is never read. A streaming text keeps arriving by deltas; a window's
  streaming text never replaces a delta of the same revision.
- State (`fugue-store/src/rows_model.rs` and `rows_apply.rs`, no GPUI, every rule a plain test), following the
  contract above `TranscriptRowsRequest`:
  - The first read is the newest window (`before_sequence` 0). A tail refresh asks `from_sequence` = the sequence
    of the newest item the last tail read returned (so it re-projects the last turn only) and replaces every held
    row that names an item at or after the window's `start_sequence`, or one with sequence 0 (still streaming), by
    the response's rows.
  - A durable event (`transcript.item` or `transcript.state`, or a resync) asks for the tail; a snapshot does only
    when it names something the windows read do not hold, so opening a session is one read. A held item whose
    sequence is below the newest window's start also asks `turn_of_sequence` for its turn, applied by the narrower
    turn-read rule (only rows whose item sequences are all in `[start, end]`, none of them 0); an item no list holds
    asks for no turn.
  - Older windows (`has_more`, `next_before_sequence`) go in front, one at a time, when the first row in view is near
    the top (the view tells the model where it is when the scroller's top row or the row count changes, so a view
    at rest asks for nothing and draws nothing); a row whose key is already held stays as held. A failed older
    read keeps the cursor and is asked again at the next move. A failed first read shows a Retry.
  - One rows read is in flight; events meanwhile make one more read after it. A response for another session, with
    an old tag, or whose `sequence` is below the last one applied is dropped.
  - `transcript-delta:<id>` changes the text of an item already held (never one older than the durable text); a delta
    for an item no list names yet asks for one tail read, however many deltas follow, and the latest one is applied
    when a window names the item. A cut text shows the host's note and "Show more" (`rows_text.rs`).
- Drawn (`fugue-modules/session/src/trow*.rs`): user and assistant messages (the footer under the reply),
  reasoning, work groups (the host's header, the failed count, entries, folds of four or more, `open_by_default`
  until the user opens or closes it), a subagent line with its `status_line` and tally, hook, compaction, vendor
  exit, code change and turn diff rows, and a quiet line for any other row. `hidden` items draw nothing. A row with
  `warning` shows its `action` label only (no approval or question action yet). Every line starts with the same
  icon slot (a dot while the step runs); group headers, folds and openable quiet rows take the keyboard focus and open
  with Enter or Space. A client writes no wording in `trow*.rs`: the compaction line, the hook title, the pills
  (locked, partial, overlapped, Open, "N failed") and the notes (a cut message, a partial file list, a locked or
  loading message) are the host's.
- Action line (FUG-551, `trow_actions.rs`, rules in `fugue-store/src/message_actions.rs`): under every user message
  (right-aligned) and every assistant message that has stopped streaming (left-aligned, the footer shares the line).
  The host's `time_label` is a caption (not a Tab stop) whose tooltip is `time_full`, then an icon-only copy button (compact control, 30 px, the one Tab stop of the line, Enter or Space) named by `copy_label`. It shows
  only when the host sent a copy label and the client holds the text (a deferred text that has arrived counts), and it
  copies the markdown shown, the whole text once "Show more" read it. After a copy the icon is a check and
  `copied_label` shows for 2 seconds in a live region (a second copy replaces the task and restarts them); the task
  removes its own entry when it fires and ends with the session. The click reads the text from the store when it happens. The line is always one compact control tall, so rows do not jump; the time is `fg_subtle`
  and the icon 70% at rest, both full on hover of the message or while focused (text is never dimmed: 5.9:1 at rest,
  7.7:1 hover on Light). A running compaction shows `max(now, updated) - started` after the host's label, in tabular
  digits, worded by the Go `FormatDuration` rule (`format_duration`, tested against
  `internal/transcript/testdata/format_duration.json`); the label is its own small view with its own ticker, so a tick repaints that label only; it ticks only while drawn and stops after one hour, keeping the last value.
  `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1` draws a host-shaped demo (labels, a footer, one running compaction) for screenshots.
- Scripted turn (FUG-643, `fugue-store/src/demo_turn.rs`, `demo_turn_script.rs`): `FUGUE_DEMO=1 FUGUE_DEMO_TURN=tail|sent|up`
  plays one turn, the same on every run, for a reader who follows the end, is parked at the sent message, or has scrolled up. A
  host made in the client answers the reads, so rows, details (one fast, one slow), an image and an older page take the path
  real answers take. Add `FUGUE_PERF=1` for frame times. How far each step moves the line being read is measured in a real layout by
  `demo_turn_tests.rs`: `cargo test -p fugue-app demo_turn -- --nocapture --test-threads=1` prints the table.
- Code block header (FUG-716): a 26 px row with the language and an icon button to copy; a tool's output card has the
  same row, with a toggle for wrapping. A fence with no language is read by strict rules (`ui-kit/src/guess.rs`: diff,
  JSON, `<?xml`, HTML elements, SQL, YAML, shell); no clear sign reads `text`, and a wrong name is worse than none. The guess is
  made where the tag is read (the painter and the headers, `code_language.rs`) and kept by the block's text. While a
  message is written, a bare fence is neither coloured nor named until it closes (`code_open.rs`). The text of
  a message is never written to, so what is parsed and copied is what came in. Math and a text shown as written are
  fenced by the app as `as-written`: no name, no guess.
- Colours in tool cards (FUG-718, `trow_colours.rs`): a command as bash (its output keeps only ANSI colours), a read
  file by its name (without the line numbers of the listing), a diff's code by the file's name, each side of a hunk
  parsed apart, at most 64 sides a card. A code block's bounds and budgets hold; a card's colours are kept.
- Text selection and code copy (FUG-610): every stretch of transcript text is selected by dragging, across rows too, and
  Ctrl+C copies it. Replies use the Kit's `TextView`. Other text (user messages, reasoning, tool command and output,
  diffs, search entries) uses `ui_kit::plain_text`, a `TextView` of one unstyled code block, because a drag only crosses
  elements that the Kit orders the same way (by paint). Its fence is left open, so a streaming text only grows and keeps
  its selection. `ui_kit::copy_exactly` on the transcript's root keeps the indentation that the Kit's Copy would trim.
  A diff is two columns (numbers and signs, then code), so only the code is selected. The highlight is the opaque theme
  token `selection`, for fields too.
  A fenced code block has a copy button in its header (`code_copy.rs`): the code only, no fences and no language;
  "Copied" for 2 seconds (the language caption hides meanwhile). The button and the card stand outside the horizontal
  scroller, so only the code moves (FUG-686).
  Limits: a row scrolled out of the virtual list is not drawn, so a selection over rows that left the view may not be
  copied; a drag that starts inside a Markdown table cell stays in that cell (Kit); the Jira card and the grid of a
  data table are not selectable.
- Reasoning rows (FUG-552, `trow_thought.rs`, rules in `fugue-store/src/rows_text.rs`): a thought that `opens` has the
  same disclosure as the folds and group headers (the chevron takes the leading icon slot, right when closed, down when open, the whole line is the hit target and a Tab
  stop with the kit ring, Enter or Space toggles). Its text is drawn plain with line breaks and spaces kept (not
  Markdown) in the small secondary type, with the host's note and "Show more" when it is cut. It is open by the host's
  `open_by_default` (true while it streams) until the user toggles it; that choice is kept per item and dropped with the
  session, so a thought that finishes closes unless the user opened it. While one streams it shows open, so the first click closes it (a click toggles what the user sees). A redacted thought has a label only, no chevron.
  A locked thought shows the host's placeholder. Deltas and entries of a thought set its text like a message's, and
  deferred text is read only while the thought is open, so closed thoughts cost no reads. `FUGUE_DEMO_ROWS=1` has a
  finished, a streaming and a redacted thought.
- Live turn, anchoring and row entry (FUG-559; rules in `fugue-store/src/live_turn.rs` and `row_motion.rs`, drawn by `trow_live.rs`):
  - No activity line (FUG-711): nothing stands under the transcript. What runs says so on its own title, which shimmers
    (FUG-706), and its static dot; subagents left running are the avatars at the composer. While a sent message has no row
    that answers it, the host's `ComposerSession.activity_label` ("Requesting…", a vendor status) stands where that row
    will come, under hook runs, as part of the sent message's row. The host says so on the rows
    (`TranscriptRowRecord.current_turn`, `preamble`, `unanswered`), so the client guesses no turn. The words stay when the
    label goes, until a row is there or the turn ends, and come back if that row is hidden again (an empty thought). A
    thought or a work group takes their place with no fade and no jump; prose takes it with the larger gap of a message.
    Only a row of the running turn shimmers; a group of this turn with a background agent still running wins over the last
    row, as it does run. Between two tools, when no row says it runs, the last row that can sweep (a work group, a thought,
    a compaction) goes on until the next one comes, past a message sent into the turn, a card or a notice, and only once
    the session was seen working. A subagent run with no step yet shows the host's words the same way, and no dot ends a run.
    `activity_thinking_tokens_label` shows only beside the title of a thought that ends the transcript. The host fields are
    unchanged; `background_agents_label` is not drawn, and the Rust host leaves it empty.
  - Anchoring: opening a session lands on the newest user message (the end when there is none), as Electron does; a message
    sent later becomes the anchor and the reply grows under it (`MessageScroller::scroll_to_item`, which the list clamps at its
    end). The row keeps 64 dp of the item before it in sight (FUG-645, `landing.rs`): it asks the list for that room when
    it is first drawn at the top, as heights are known only then, and `Anchor` remembers where the view came to rest. A reader who has scrolled up is never moved, and that message is not anchored later either. "Scrolled up" means the view is not following the tail and is not where the app parked it (`Anchor` remembers the offset it parked at), so a second message sent while the view still stands at the first anchor is anchored too. A message counts as new once, by its id.
  - Holding the view (FUG-644, `fugue-store/src/hold.rs`): opening something in a row, "Show more", selecting text and pressing
    a link keep the view where it is and stop the follow, in the transcript and in the subagents slot. The follow comes back at
    the end or with "Jump to latest". A message sent while the view is held is still anchored. Closing what was opened, with the
    view back at its end, follows again. A running subagent's rows are read again as a whole, so its slot puts a reader who is
    not at the end back on the row they were at, by its key.
  - Keeping it open (FUG-644, `fugue-store/src/rows_keep.rs`): the host says whether a thought, the items nested under a
    subagent and a subagent's work group are open, and folds four neighbours of one kind into one closed line. A press inside a
    row, or a selection, keeps open what is open there until the reader closes it, and a fold that takes in a line the reader
    opened shows its lines. What nobody uses still follows the host.
  - Room under a sent message (FUG-656, `fugue-store/src/room.rs`, drawn by `sent_room.rs`): the list clamps at its end, so
    the last row is at least as tall as what is left of the view under the rows from the message on. The reply takes that
    room up as it grows and the view does not move, not even once the reply is longer than the view; "Jump to latest" is
    hidden until then and gives the follow back. The rows tell their own heights when drawn, as the list gives none; one
    that may have changed counts as nothing for a frame, so the room is never too short. A session that is opened again
    gets no room, and a reader who left the message is not moved.
  - Running below (FUG-646): "Jump to latest" has a static dot while a turn runs and the reader is not at the end, and its
    tooltip says so; the button in the subagents slot has the same for an active run. The dot asks for no frames.
  - Row entry: a row that arrives live fades in over 160 ms (a constant-length animation: the wait, then the rise), 60 ms after the one before it, at most six waiting, timed on a monotonic clock (the rest of a
    burst shows at once). Rows present at open and rows an older page brings in front never move. Under reduced motion no row
    fades (see Motion).
- Accepted limits (FUG-559):
  - On open, if the last user message is taller than the view, the view lands on the top of that message and shows only its
    start and not the reply. This is accepted and is the same as Electron.
- Markdown (FUG-559, `alerts.rs`, `md_alert.rs`): `> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` and `[!CAUTION]` are callouts
  with an icon and a tone (note: info, tip: success, important: neutral, warning, caution: danger) and no coloured edge. The title
  is the marker's own word ("Note"), so it is the text's and not a client word. A `$$` block shows as its source in a code block with no language header; an alert marker counts only on the first line of a quote;
  mermaid is a fence and already does. Gaps against Electron's `MarkdownView.tsx`, not done: inline `$x$` math stays text; no mermaid
  preview and no rendered KaTeX; no local image (see above); no file-reference cards, link badges or mention chips; no `markdown`
  fence preview; task-list boxes follow the Kit; a lazy quote continuation ends an alert; footnotes and link references do not
  cross a fence or an alert (they are parsed apart).
- Links and images follow the host's annotations only; see "Link policy".
- Scrolling stays the Kit `MessageScroller`: the scroller is spliced, prepended or appended by what each answer
  changed, and only the rows that name a changed item are measured again.
- Differences from Electron: no image is drawn (no HTTP client, no `ReadLocalImage`), no subagent slot (1.8), no item
  detail drawer, no approval or question actions.

## Composer (FUG-413)

![new session, dark](shots/composer-draft-dark.png)
![new session, light](shots/composer-draft-light.png)
![the agent panel of a new session, dark](shots/composer-agent-panel-dark.png)
![the agent panel of a new session, light](shots/composer-agent-panel-light.png)
![a turn runs and the field is empty: Stop, dark](shots/composer-running-dark.png)
![a turn runs and the field is empty: Stop, light](shots/composer-running-light.png)
![text while a turn runs: Steer, and a second Stop, dark](shots/composer-steer-dark.png)
![text while a turn runs: Steer, and a second Stop, light](shots/composer-steer-light.png)
![the agent panel of a running session, dark](shots/composer-session-panel-dark.png)
![the agent panel of a running session, light](shots/composer-session-panel-light.png)
![prompts the host holds, dark](shots/composer-queued-dark.png)
![prompts the host holds, light](shots/composer-queued-light.png)
![a narrow slot: mode as an icon, dark](shots/composer-narrow-dark.png)
![a narrow slot: mode as an icon, light](shots/composer-narrow-light.png)

The composer sends what the user typed and draws what the host says; the rules stay in the host (FUG-396, FUG-402).

- Open session: `GetComposerState` says what Enter does (`enter_action`: send, steer, queue or blocked, with the host's
  `blocked_reason`), the session's facts (`session`: state, activity, model, vendor, workspace, mode: no `ListSessions` read),
  the stopped line, the mode options and chip, and the prompts the host holds (`queue`). The client acts on the action and
  words nothing itself: a blocked composer draws the host's sentence above the input and as the tooltip of the disabled
  button. Stop calls `Interrupt` while a turn runs, one the vendor began by itself included: the state then still reads
  `ready` and `session.own_turn` says that it runs, so a message can be sent meanwhile. While the vendor holds the prompt before it starts it (`activity` is
  `queued`, Claude) a line says so with a Cancel (`CancelSessionQueued`). The mode chip offers only the host's modes (and is
  inert when the host says read-only); the model chip offers only the rows of the host's menu for the session's
  vendor, read when the panel opens. The effort level of a running session is the host's too (`effort_options`,
  `effort_chip`, `effort_reset_note`; `SetSessionEffort`, FUG-578): a read-only chip disables the levels with the host's reason.
- Layout (FUG-606): a box with no edge and no shadow. With an empty field it is one row: "+", the field and one 32 px
  button for what Enter does (send, stop while a turn runs and the field is empty, steer or queue). With any text in the
  field, white space included, or while it is expanded, the field takes the whole width on a row above the buttons
  (8 rows, then it scrolls); files and pastes alone do not unfold it. The change takes 200 ms, ease-out, with the bottom
  edge fixed: the text fades in as it rises and the placeholder fades where it stood, and emptying the field plays it
  backwards, the departed text drawn as a picture that is never the field's value (`composer_unfold`). It turns round
  from where it is, jumps under reduced motion, and another session's draft is shown as it is at once. The height runs
  from what was last drawn to the new goal, so a turn-round or a change of line count does not jump. In the middle of a
  new session the lower edge stays too: title and box are one column that moves up by what the box gains, up to the field's
  8 rows and as far as there is room above; after that, and in a short slot, it grows downward into the scroll
  (`composer_draft`). The expanded field grows both ways. A second Stop
  slides in while a turn runs and there is text, and the expand button is offered beside them from three lines of text or
  while expanded. "+" lists Add files, Prompt history, Mention a file and Commands; the last two insert `@` or `/` as typing
  does. The row under the box has, at the left, the Workspace chip (new session only), the permission mode and MCP, and at
  the right the model with its effort, the limits and the context ring. The mode is its icon alone at the vendor's default (no mode id,
  or `default`; Codex names its default `on-request/workspace-write`, which shows its name). Under 420 px of box the mode
  and workspace are icons, the effort is left out and the placeholder is shorter. The mode's icon takes the warning
  colour when the mode approves by itself and the plain foreground for any other mode that is not the default. Panels of the lower row stand just over their chip and may cover the
  box; "+", the history and the caret menus stand over the box. The host's reasons, failures and held prompts fold in
  above the box. A docked composer ends `COMPOSER_DOCK_PAD` (6 px) above the bottom of its slot: the row's chips carry
  their own air (FUG-607).
- Model panel (FUG-578, FUG-607; see "Composer panels"): other vendors' tabs are disabled in a running session. It
  stays open after a pick; Escape, a press outside and the chip close it. It opens from the chip or Cmd/Ctrl+Shift+M; the
  arrows and Enter work from the filter, and Tab reaches the rows and the slider. It stands just over its chip and is
  pushed lower only with under 300 px free there; only the list scrolls. Mode and workspace menus close on a pick.
- Prompt queue (FUG-414): a vendor that cannot steer (Antigravity) takes one turn at a time, so while its turn runs the
  host says `queue` and Enter calls `QueuePrompt`. The host holds up to 10 prompts per session in memory (a host restart
  loses them; their text is never logged) and sends the next when a turn ends in success; Stop, a failed turn and closing the
  session drop them. A list above the composer shows each prompt's one-line preview with a cross (`CancelQueuedPrompts`
  for one) and Cancel all. A change reaches the client as a `vendor_session.queue` event on `vendor-sessions`. A prompt the vendor
  refuses is dropped alone and the rest still send; when the host drops prompts without sending (Stop, a failed turn, a locked
  vault, a closing session) `queue_notice` carries its line ("2 queued messages were not sent: ...", never prompt text), drawn above
  the list with a dismiss when nothing is held. A cancel that finds its prompt already sent answers with the host's own line.
  The queue holds at most 10 prompts and 32 MiB per session (128 MiB in all); past that the host refuses with `vendor.capacity`.
- New session: the sidebar's New session opens `GetDraftComposer` for the workspace of the selected session (else the
  first). The composer stands in the middle of the slot under "What
  should the agent do?"; after the host accepts the first prompt it glides down to its place (420 ms), and a failed send
  does not move it. The agent panel shows the host's groups with their reasons ("Timed out", "Could not check") and the
  rows of a dimmed group cannot be picked; the effort levels and the mode chip follow. A Workspace chip names the workspace and the folder the session
  would run in (the host's `workspace_name` and `folder_name`); with several usable folders it picks one, which is what the
  host's "Pick one of its folders" points at. Every pick is read again from the host with the
  choice, so the menus, the chips' texts and the send guard are the host's. A group that is `loading` is read again
  every second. Send calls `StartSession`, then `Send` for the first prompt under its own command id, and the
  new session is selected and its transcript opened. If the start worked and the first send failed, the session opens
  with the text kept and the failure shown, so one more Enter sends.
- Behaviour: a write in flight disables every button and keeps the text; the input is emptied only on the host's
  accept (`ComposerEvent::Clear`); a failure shows a fixed sentence chosen from the host's public error code (the
  host's message text is never shown, as everywhere else in this client) above the input. A call lost to the client's own `unavailable` or `deadline_exceeded` is
  repeated as the same op under the same command id, whatever the state says by then (the host dedupes by id; a Send is
  not a Steer to it); any code the host sent is an answer and the next try is new. A start's retry matches on the
  draft only, its first send's on the text, and the start's first send travels as `{start id}.send`. Stop, mode, model
  and Cancel never drop a pending repeat. The accepted text clears the input only if the input still holds it, and
  the new session opens only if the draft is still showing. The error has a close button. Text typed for one session or draft is
  kept when another is opened and comes back with it. IME composing is untouched: the Kit input is the same.
- Stopped session (FUG-558): a session whose process is gone (`stopped`) shows a calm info-tone banner between the transcript
  and the composer, with the host's own words (`StoppedBanner`: title, reason, next; the host's `resuming_hint` replaces
  `reason` while a resume runs, so the banner keeps its height). It shows only when the host says `needs_banner` (a quiet stop has none: Send resumes it).
  Resume (primary) calls `ResumeSession` with the session id only, so the host keeps the session bound to its root; it is
  offered when `session.resumable` is set and is also a button in the slot header. New session (secondary) opens the
  sidebar's draft in that session's workspace with its vendor, model, effort and root picked (`DraftChoice`, read again
  by the host). Close (secondary, offered when the host sets `closable`, which it does for a detached session) calls `CloseSession`:
  the host records the session as closed by `user_request` (a detached session has no live process, so it is closed in the
  store) and keeps its transcript and stored resume id, so Resume still works after it and there is no confirm. One write runs per session: while Resume or Close
  waits for the host every button is disabled and Resume shows its busy state; Resume stays pending after the host accepts it
  until a state read shows the session no longer stopped (at most two answers, so it is never locked for good). A failure shows in
  a danger banner under the info banner, with a Dismiss, also when the stop is quiet and Resume came from the slot header. It shows
  the host's own sentence when the host sent one (`ErrorDetail.user_message`, the fixed refusals of a stopped session such as
  "This vendor cannot resume a session. Start a new session."), else a fixed sentence chosen from the host's error code. Buttons are `Compact` (30 px) and keep the
  Kit's focus ring and tab order. The banner takes its height from the transcript above, so the composer does not move.
  Contrast: message text 13.7:1 (Light) and 13.5:1 (Dark), the title 5.6:1 and 6.6:1 (info tone over its 14 % wash),
  Resume's label 17.0:1 in both (measured from the shots). Demo: `FUGUE_DEMO=1 FUGUE_DEMO_STOPPED=1` answers every composer as a detached,
  resumable session; `FUGUE_DEMO_STOPPED=pending` also presses Resume, which no host answers. Code: `composer_session.rs`
  (hostlink values), `composer_stopped.rs` and `composer_write.rs` (rules, tested in `composer_stopped_tests.rs`),
  `fugue-modules/session/src/stopped_banner.rs` (drawing), `demo_stopped.rs` (demo).
![stopped session at rest, dark](shots/stopped-banner-dark.png)
![stopped session at rest, light](shots/stopped-banner-light.png)
![keyboard focus on Resume, dark](shots/stopped-banner-focus-dark.png)
![keyboard focus on Resume, light](shots/stopped-banner-focus-light.png)
![Resume pending, dark](shots/stopped-banner-pending-dark.png)
![Resume pending, light](shots/stopped-banner-pending-light.png)
- Allowlist (`allowlist_tests.rs`, pinned): `Send` and `Steer` 257 KiB (a prompt is at most 256 KiB, checked before a
  request is built, never cut; ids and framing are the rest; the host's own cap is 25 MiB because of attachments, which
  this client does not send), `StartSession` 2 KiB, `SetSessionMode`, `SetSessionModel` and `SetSessionEffort` 1 KiB, `Interrupt`,
  `CancelSessionQueued`, `GetComposerState`, `ResumeSession` and `CloseSession` 512 B, `SendWaitingNow` 1 KiB, `GetDraftComposer` 2 KiB, `ListSessions` 16 B.
- A prompt is never logged: `SendRequest`, `SteerRequest` and the link's command type print its size only.
- Code: `fugue-hostlink/src/composer*.rs` (values, calls, link), `fugue-store/src/composer_model.rs` and
  `composer_write.rs` (state, no GPUI, tested in `composer_tests.rs`), `composer.rs` (GPUI store),
  `fugue-modules/session/src/composer.rs` (view), `composer_row.rs` (buttons), `composer_unfold.rs` (the box unfolding), `composer_status.rs` and `composer_status_data.rs` (the row under the box), `composer_tray.rs` (the lines above),
  `composer_panels.rs`, `composer_agent.rs` and `composer_agent_view.rs`, `composer_effort.rs`, `composer_filter.rs`,
  `composer_menus.rs` and `popout.rs` (what opens out of a chip),
  `composer_arrival.rs` (the glide); `ui-kit` has the motion (`reveal.rs`, `glide.rs`) and the controls (`panel.rs`, `step_slider.rs`).
- Demo (FUG-578): `FUGUE_DEMO=1` answers the composer with made-up values (`demo_composer.rs`); `FUGUE_DEMO_COMPOSER=running`,
  `queued` or `sending` (a Send is never answered) sets what an open session is doing.
- Differences from Electron: no client-side queue of prompts (a queued prompt is the host's `queued` activity, with one
  Cancel); no attachments, slash or mention menus, approvals, context and MCP chips (1.6, 1.7, 1.9); the sidebar lights no session while a draft is open; error text is chosen from the code, not from the host's message.

## Approvals (FUG-416)

![a calm card, dark](shots/approval-calm-dark.png)
![a calm card, light](shots/approval-calm-light.png)
![a careful card with hidden characters, dark](shots/approval-careful-dark.png)
![a careful card with hidden characters, light](shots/approval-careful-light.png)
![an expanded full input that overflows, with its scrollbars, dark](shots/approval-fullbox-dark.png)
![an expanded full input that overflows, with its scrollbars, light](shots/approval-fullbox-light.png)

A session that waits for approval shows one card per pending request after its last row, and answers go back with one click. The
host decides how a request is worded, ranked and answered (FUG-415, `ApprovalCard`); the client draws it.

- Read: `InteractionService.ListPending` (`fugue-hostlink/src/approvals.rs`). The `interaction` topic is followed by the tree
  link, which also forwards its signal here (`ApprovalsUpdate::Signal`); the store reads the list again. One read runs at a time,
  a signal during it asks for one more, and every read takes a number in call order, so an older answer never replaces a newer one
  (`fugue-store/src/approvals_model.rs`). A failed read keeps the cards shown. The list is filtered by the open session.
- Card: title, worker label, the risk pill with the host's `label` and `tone` (a `careful` request gets a strong pill, a
  coloured border and icon), summary, the preview in monospace, a warning when `has_hidden_characters` is set, "Show full" /
  "Show less" when the host gave a full input, and the actions in the host's order and emphasis (`explanation` is the tooltip).
  Every text is drawn literally; nothing is decoded. The raw `summary` and `detail` are never drawn, except `detail` as the
  full input when `full_input_is_detail` is set; when `full_input_omitted` is set there is no "Show full" and `detail` is never
  used in its place (`full_input_of`, tested). The preview (at most 8 KiB) is drawn in full, with no height cap. The full input (up to 256 KiB) sits in a box
  that scrolls with a scrollbar that stays visible at rest (`ui_kit::scroll_y`; the Kit theme sets `ScrollbarMode::Always`, since gpui-component has no per-area mode and hides the bar until hover on Linux), as does the region of cards below the transcript, which is as tall as its cards up to 55% of the window. Every host
  string is forced left to right in logical order (`ltr`: each line is LRM, LRO ... PDF, and any bidi control in the text is
  dropped). On Linux gpui's cosmic-text shaper does not honour the override (a Hebrew command was shown reordered), so the host
  escapes strong right-to-left characters of the preview, full input and summary as `\u{HEX}` and sets `has_rtl_characters`;
  the card then shows a muted warning line. The card-level `has_hidden_characters` and `has_rtl_characters` also cover the title, summary and vendor-written labels and explanations. Prompt and host wording are not escaped and keep the `ltr` wrap; a bidi control in a host string is shown as a visible escape by `ltr`. Ligatures are off in the code boxes. When the host
  offers no full input but the preview leaves something out (`hidden_field_count`, `text_truncated`), a muted line says so, and
  each action's `explanation` is drawn under the buttons as well as in the tooltip.
- Answer: a click sends `Answer` with the action's `outcome` and `option_id` unchanged under a fresh command id and no text. While
  it is in flight every button of the card is off, so a double click sends one answer; "Answering..." shows until a read that
  started after the answer came back no longer lists the request. A lost call (`unavailable`, `deadline_exceeded`) or a
  reconnect keeps its command id for the next click on the same action; any code the host sent is final and the host's error shows
  inline as a fixed sentence (`approvals_words.rs`).
- Question and select requests have no actions and show a read-only row with the host's `prompt` ("Asked you: ..."). Answering
  them belongs to the Inbox.
- Safety: no keyboard shortcut answers anything and the composer's Enter never reaches a card; a button acts on a click, or on
  Enter or Space while it has the keyboard focus (nothing focuses one by itself). The preview, summary, detail and full input are
  never logged: the types that hold them print sizes only, and the generated messages have no `Debug` of theirs (`build.rs`).
- Allowlist (pinned): `ListPending` 16 B (an empty request), `Answer` 128 KiB since FUG-418 (the host's `InteractionRequestMaxBytes`: one 64 KiB secret value beside four 16 KiB answers). The
  answer to `ListPending` is up to about 29 MiB; the transport reads up to 32 MiB (`MAX_MESSAGE_BYTES`), and a test decodes one
  that size.
- Code: `fugue-hostlink/src/approvals*.rs`, `fugue-store/src/approvals*.rs`, `fugue-modules/session/src/approval_card.rs` and
  `approval_preview.rs` (the cards sit in `transcript_view.rs`).
- Differences from Electron: the cards sit in their own region under the list, so they stay in view while the history is scrolled,
  and scroll after 55% of the window's height; no "Open inbox" button (the Inbox is a later ticket); the pill, the warning and the
  buttons come from the host's card, not from the client's own risk and environment rules.

## Inbox (FUG-418)

The rail's Inbox opens a slot that lists every pending request: a confirm or select request as the same card as in the transcript
(`approval_card::card`), a question as a form, a team proposal read-only with a note (1.10b). A question's row in the transcript
carries "Answer in Inbox", which opens the slot with that request first. The list is the approvals model's (one re-read on the
`interaction` topic); the rail's dot and tooltip count come from it.

- Rules come from the host as data (`QuestionForm`: `requirement`, `max_text_bytes`, `too_long_message`, `SecretForm` wording,
  `cancel_action`, `submit_label`); an unknown requirement reads as `unanswerable` and offers only the cancel action. The draft
  per request (`fugue-store/src/approvals_draft.rs`) holds what is chosen and typed and decides whether submit is on; text is
  counted in UTF-8 bytes. Submit sends outcome `answered` with one reply per question (`approvals_form.rs`).
- A secret question: pick a saved secret (global ones and those of the card's workspace) or type a value once, optionally saved
  to the vault under a name (workspace scope only when the host named the workspace). A typed value stays in its masked field and
  only its length is kept in the draft; it is read once into a `SecretText`, the field is emptied at once, a failed answer asks for it
  again (under a new command id), and the vault locking empties every field. No type that can hold a value derives `Debug`.
- A retry reuses its command id only when the whole answer matches (`QuestionsKey`); an answer with a typed secret is never repeated.
- Layout-shift guard: a card whose position among the cards changed ignores clicks for 300 ms (`MOVE_GUARD`), in the Inbox and in the
  transcript, because both answer through the same state.
- Code: `fugue-hostlink/src/approvals_form.rs`, `fugue-store/src/approvals_draft.rs`, `fugue-modules/session/src/inbox_*.rs`.

![Inbox, a confirm card and a question](shots/inbox-confirm-dark.png)
![Inbox, a question with options and free text](shots/inbox-question-dark.png)
![Inbox, a secret question](shots/inbox-secret-dark.png)

## OS helpers and the path field (FUG-452)

`ui-kit` wraps what the platform does for a view, so a module never calls gpui for it. `fugue-store` may not depend
on `ui-kit`, so the composer's attach dialog and the transcript's copy stay in the store.

- **Clipboard** (`clipboard.rs`): `copy_text(text, cx)` and `clipboard_text(cx)`. Text read back is untrusted data.
- **File dialogs** (`dialogs.rs`): `pick_paths(PickOptions { kind, multiple, accept_label }, cx)` and
  `pick_new_path(directory, suggested_name, cx)` return a future of `Dialog::{Chosen, Cancelled, Failed}`. Show nothing
  for a cancel and a calm sentence for a failure.
- **Path field** (`path_field.rs`): every path field of a form is a `PathField`: a label, a typed text field and
  "Choose file…" or "Choose folder…", with help, warning and error lines and a disabled state. A form keeps it as an
  entity and listens for `PathFieldEvent::{Changed, Submitted}`:

  ```rust
  let key = cx.new(|cx| PathField::new(PickKind::File, "Private key", window, cx).help("The host reads this file."));
  cx.subscribe(&key, |form, _, event: &PathFieldEvent, cx| { /* enable the button */ }).detach();
  ```

  The client never reads or stats the path. A chosen path that is not UTF-8 or holds a control character is refused,
  not changed. `set_warning` shows the host's display text for hidden characters (the client has no rule of its own);
  it goes away when the value changes. While a form's window composes text (IME), `is_composing` says so.
- **Reveal and open** (`system_open.rs`): `LocalPath::new` accepts only an absolute UTF-8 path of at most 4096 bytes
  with no control character, `..` or leading `//`. `reveal(&path, cx)` runs nothing. Opening can run a program, so
  `open_approved` takes only `HostApproval::host_said_open(path)`, built from a host answer (the local file open
  decision, FUG-459). Links are not paths: they keep their own checks and `cx.open_url`.

Limits of gpui 0.3.0: a dialog cannot show hidden files by request or start in a chosen folder (the Electron key file
dialog did both). The platform's own key shows hidden files (Ctrl+H in GTK, Cmd+Shift+. on macOS). Linux dialogs need
the desktop portal. Reveal and open report no failure. A disabled field's text input stays a Tab stop (a Kit input does).

Below: empty, filled, error, host warning and disabled, taken with
a temporary demo window that is not committed (no screen uses the field yet):

![path field, dark](shots/path-field-dark.png)
![path field, light](shots/path-field-light.png)

## What an agent asks the app to show (FUG-514)

An agent's session can ask the app to open a screen, fill a form or offer an action. The app saves, deletes and runs
nothing by itself. This part serves every module.

**To let an agent open a module's screens** (`fugue-app/src/agent_demo.rs` is a made-up module that does all of it):

1. Implement `fugue_store::AgentScreen` for the view of the module's slot: `IDS` (the screens' ids in the host's
   registry), `SLOT`, `show`, `holds`, `secrets`, `holds_unsaved`, `showing`, `lock`, and where they apply `saved` and
   `target_is_place`. The trait says what each owes. `show` is handed an `AgentFill`: check the request, set the form to
   the saved item or empty it, fill it from `request().draft`, keep the fill until a save has succeeded and give it back
   from `showing` while the view holds that page (`request().screen` says which screen). A screen that has to wait for a
   read before it can fill sets the form to the saved item, or empties it, first. A typed secret counts as unsaved in
   `holds_unsaved`, also when nothing else was changed.
2. In the form: mark every field the agent filled (`ui_kit::FormField::filled_by_agent` or `ui_kit::agent_marker`, while
   `AgentFill::is_agents`), call `AgentFill::edited` when the user changes a value, and draw `ui_kit::secret_note` under
   a secret field with the place by the form's values now. Nothing makes the compiler ask for the mark: a review does.
3. On Save, Test and Connect, drop each stored secret that `AgentScreen::drops_secret` says. A form that is a child
   entity of the registered view asks `AgentFill::drops_secret` with its own values instead: the trait method would read
   the form while it is being updated, and gpui stops the app.
4. Add one line to `table` in `fugue-app/src/agent_screens.rs`. A test fails when an id is registered twice.
5. If the module must do something when its slot is opened, its line is in `slot_opened`, which a press uses too.
6. Call `fugue_store::agent_screen_contract` (feature `test-support`) on the view in a test of the module.
   `fugue-store/src/agent_screen.rs` lists what it cannot check.

With `load` on click, before the click nothing is read that reaches another machine and the item is not opened. A module
may read its own list from the Fugue host, and restore from it what the user already had open (a tab, for one).

The connection form of the Database module is the real example (`database.connection`, FUG-520).

- **Link** (`fugue-hostlink`, `agent*.rs`): one `UiActionsService.Watch` stream per window, `GetRequest` and
  `MuteUISession`. An event is checked on arrival (size, counts, lengths, known kinds) and a bad one is dropped whole.
  Values are plain text: never logged, never in `Debug`. A stream that ends is opened again with the topics' pauses. A
  new connection opens no watch by itself: the app asks once it has read the vault. A no the host could not be told is
  tried again with the same pauses, on this connection and the next, for ten minutes. One that the Connect code says no
  retry can fix is dropped.
- **Store** (`fugue-store`, `agent_*.rs`): each window has an `AgentStore`. The latest request per screen and target
  wins, one that ran out is dropped, a move to another workspace (also one made with no connection) drops what was for
  the one left, and a vault lock drops everything, an answer still on its way to a card's read included. The request a
  screen was given stays known, whole (`shown`), while the module's view reports it (`showing`), with its slot open or
  closed, and goes with a vault change. A session that is gone takes what it still asks for, not the record of a page it
  filled. A banner reads `AppFrame::agent_shown`; dismissing it only marks the request (`dismissed`), since the page may
  still hold the form.
- **Frame**: the window watches the workspace of the active slot's draft, else of the session the person is on or left
  last, else the one in view. The watch is open also with no screen, so that an agent is told "not supported" and not
  "no window". Behind the vault gate, and until the saved layout has been read or the read has failed, nothing is
  watched.
- **Slot** (`agent_slot.rs`): a pushed request opens its slot in an Empty slot, else beside or under the active one,
  else under another. The active slot and the keyboard stay where they are, nothing is closed or replaced, a hidden
  sidebar stays hidden and no window is raised. While the saved layout is still to be restored (a read that failed), no
  slot is opened, since that would give the restore up: only one that is open is used. The slot takes the request's
  workspace just before the request is shown, so a question that is answered no moves nothing.
- **No room**: the window says once that something waits ("Restore the slot to see it" when restoring is enough, else
  "Close a slot to see it"), says it again only after nothing has waited and at most once a minute, and tries again at
  each change of the grid until the request runs out (30 s). While the saved layout is still to be restored and there
  is room, only the user's own press may open the slot, so it says which ("Open Accounts to see it"). Before the first
  answer about that layout nothing is said.
- **Two windows on one workspace**: the host sends a request to the window whose watch is newest, which need not be the
  one the user is in.
- **A yes first**: unsaved work, or a draft for a saved item the session did not open itself, is never written over, and
  a request the user did not press does not take a view to another workspace by itself (`AgentScreen::elsewhere`). The
  request then stays in `AgentStore::asking`, with its reasons, until the question the frame draws is answered (`accept`
  or `decline`, below).
- **The vault stamp**: a request says in which state of the vault the host made it. One of an earlier state or another
  run is dropped, one of a state the app has not read waits for that read (`fugue-store/src/agent_stamp.rs`).
- **Action cards**: this client draws an action entry read only, so `AgentStore::open_request` (by `GetRequest`) is not
  wired to a card yet. What it reads opens as a press does: it takes the keyboard, and the active slot when the grid is
  full. A request that no longer waits is said as gone.

## What the user sees when an agent opens or fills a screen (FUG-515)

The frame draws it above the body of the slot (`fugue-app/src/agent_notices.rs`, `agent_frames.rs`), so a module writes
nothing for it and the form is never covered. The drawing parts are in `ui-kit` and know nothing of agents (`Banner`,
`ChangeTable`, `agent_marker`, `secret_note`, `warning_line`); the rules are pure and in `fugue-store`
(`agent_fill.rs`, `agent_value.rs`, `agent_words.rs`).

- **Banner**: "<session> opened this.", "<session> filled this form. Check it before you save." or, for a target that
  is a place, "Check it before you run it." The session label, which the host makes, and at a place the names of the
  fields that moved, are the only words in a sentence that did not come from the app: the request's title and values are
  in none. Dismiss hides it and keeps the record.
- **Question**: asked when the store says a yes is needed. It takes no focus and is not modal. "Replace" or "Open" gives
  the request to its screen; "Keep mine" drops it and mutes that screen and target for the session. Nothing is filled
  before the yes. The oldest question of a slot is asked first.
- **Presses**: a question's buttons are those of its request and its reason. A press that began on another answers
  nothing, and one within `MOVE_GUARD` of a question appearing, or of what it shows changing (its words, a row, the line
  about the secret), is ignored.
- **A low slot**: the banner and the question never take more than the slot has. The table gives way first, then both
  scroll as a whole, with their scrollbar, and a button that gets the keyboard is brought into sight. The form keeps
  some room where there is room for both (`agent_notices_room.rs`).
- **A newer draft** that takes the place of one on screen says "<session> sent a newer draft." **A refusal** by the
  screen says "<session>'s draft could not be filled in.", and the page it had keeps its banner. One that comes after
  the screen took the request (`AgentFill::refuse`) says the same sentence and leaves no banner; the screen gives the
  refused fill until its page shows something else.
- **Expiry**: the host's 30 s is for delivery. A question that is on screen waits for its answer; once answered the
  request has 30 s to reach its screen. One whose slot is not drawn (maximized away, closed, behind the gate) runs out as
  any request does, so a question hidden after its time is gone at once.
- **Changes**: the fields of the fill that differ from the saved record as it reads now: trust anchors first, then
  where the secret goes, then the lists that may move it, then the rest, with "not known" where the module gives no saved
  value. How many there are is said on screen only where rows are left out. A list is one field: an entry the other side has too, wherever it stands, is only counted ("in another order"
  where those that both have do not keep their order), the others are written one line per attribute, those that decide first. At most 64 rows and 40 lines a side (the last line
  says how many are not shown, and how many of them decide), and no rows while the table is closed. The rows scroll,
  also by keyboard.
- **The secret**: it is dropped by whatever sends it with the form's values (Save, Test, Connect) when a field of the
  fill that decides where it goes or what is trusted there differs from the saved value at that moment, whoever typed it
  last, and no new secret was typed (`AgentScreen::drops_secret`). A saved value that is not known differs. Every list
  decides; its row says "May change where the secret is sent" where nobody gave it that role. The frames say so only
  where a secret is stored, also for a place, whose line names the fields that changed since it has no table. The
  question compares the value as the agent sent it and errs towards removing.
- **Values** are untrusted: one line each, control, bidi and invisible characters written as codes, spaces at the ends
  or beside each other made visible and a long run of them counted, cut with the cut shown (`ui_kit::one_line`, the
  rule of the data grid's cells). A value is written as it is spelled; where it and the saved one together have letters
  of two scripts, a line under the row names one ("Contains the Cyrillic letter ..."), so that a look-alike host is
  seen. Look-alikes inside one script, and signs that are no letters, are not marked. A module's own inputs show what
  they hold.
- **Cost**: what the frames say is worked out when a request, a question or a registered view changes, not on each
  frame, so a streaming transcript costs nothing here. A list of 100 entries of 8 attributes, all changed, took under
  1 ms a time in a debug build.
- **Motion**: both unfold and fold with the kit (`fold`), are final at once with reduced motion or a window behind, and
  what is leaving takes no press and no key.

**A real screen** (`fugue-modules/database`, FUG-520): `slot/agent.rs` takes the request, `agent.rs` says what the form
takes of a draft and `form/agent.rs` what the page says and which stored secrets go. Copy from it: a fill is checked
whole and goes into a new form; the SSL floor and an SSH name are judged again against the record as it is read now; a
Test that would send a stored password to a changed place does not run; a moved connection asks for its environment
label again; SSL off that an agent set does not stay once the host or the tunnel would not start that way; and what
is read for a request reads no server.

### The look of the question and the banner (FUG-732)

- **One surface** (`Banner::quiet`): the fill, hairline and radius of the app's cards. Nothing inside has a fill of its
  own; only the blocks of the list and its ring, while it has the keyboard, have a border. The tone is on the icon alone;
  the words carry the status.
- **One block a group** (`ui_kit::grouped_rows`, the Kit's outlined `GroupBox`): the rows that belong together share one
  hairline border with the four outer corners rounded, one step less than the card's, and one hairline divides two rows.
  The caption stands over its block. The list is wider than its column by `CHANGE_LIST_REACH` before and
  `CHANGE_LIST_REACH_END` after, where the ring and the scrollbar stand clear of the blocks; whoever holds it takes the
  same as negative margins outside anything that clips.
- **A change is one line** (`ChangeTable`): the label, the old value, an arrow and the new value, the new one the
  strongest. The label and old columns are as wide as their longest entry, at most 25 % and 30 % of a row, so that the
  new value is never the narrower one, and longer ones wrap in their column. A tab and the arrow sign are written as
  their codes here, and ligatures are off, so that no value can pass for "old, arrow, new". "3 changes" is said over the list only where rows
  are left out or out of sight. A caption ("What is trusted", "Where the secret is sent", "May change where the secret is
  sent", "Other changes") is said once over its rows, in the colour of the text; with no field that decides there is
  none. A screen reader hears it with each row. A group stands as far from the one before it as the first from the lines
  said about the block (`CHANGE_GROUP_SPACE`). Under 520 px of slot the label stands over "old, arrow, new".
- **One column** (`ui_kit::form_column`): the blocks and the form under them share their left and right edges. A
  module's form stands in the same column; a part that pads its own sides, as the Database form's header and foot do,
  takes `ui_kit::form_width`.
- **Buttons** are at the trailing edge, "Keep mine" then "Replace", of one size and neither primary. "Show changes" has
  the kit's chevron before it, which turns with the state (`disclosure_button`).
- **A filled field** has the agent's icon after its label, with "Filled by the agent" as its tooltip and for a screen
  reader (`agent_marker`): the banner says it once in words.

**Seeing it**: `FUGUE_DEMO=1 FUGUE_DEMO_AGENT=<scene> cargo run -p fugue-app`, with `opened`, `filled`, `unsaved`,
`saved`, `both`, `changes`, `newer`, `refused`, `long`, `hostile`, `script`, `narrow` or `low` (a window 600 high);
`FUGUE_DEMO_SCALE=1.5` for large text.
