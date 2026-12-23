# ADR 0004: The target desktop client is GPUI in `desktop-gpui/`; Electron stays the release build until cutover

- **Status:** Accepted by the owner, 2026-12-17. Amended 2026-12-20 by the Cutover section below (GPUI is now the default build and Electron the frozen fallback; the title and Decision 2 keep their original wording as history). **Superseded in part by [ADR 0005](0005-core-in-rust.md) (2026-12-23):** statements that the Go core stays unchanged are superseded by ADR 0005 (the core moves to Rust module by module in `core/`). The GPUI client decision remains in force.
- **Date:** 2026-12-17
- **Roadmap item:** FUG-384 (epic)
- **Design:** `desktop-shell` (ES-01, ES-05, section 7), `host-api`, `desktop-gpui-architecture`.

## Context

ADR 0003 moved the desktop client from Gio to Electron. Two things changed since then.

- **RAM on 8 GB machines.** The Electron shell alone measured about 209 MiB PSS with no window open.
  A full client (several sessions, editors, a terminal, a data grid) must stay under the ES-E01 budget of
  1 GB PSS at full load, and on an 8 GB machine that also runs the vendor CLIs, a browser and an IDE,
  the headroom Chromium takes is the first thing to go.
- **The research report "Lộ trình phát triển Electron 2026"** compared the options for a client that
  keeps the Go core and the Host API as they are. A Rust renderer with GPUI and GPUI Kit removes the
  web runtime; the dependency supply chain moves from npm to crates.io. Two spikes measured the cost
  of the move (see Evidence).

The Go core and the Host API (`proto/fugue/*/v1`) do not change. Only the client does.

## Decision

1. **`desktop-gpui/` is the target desktop client.** It is Rust: `gpui` 0.3.0 and `gpui-component`
   (GPUI Kit) 1.0.0. It talks to `fugue serve` only through the Host API, as client kind `app`, like
   `desktop/` does. It holds no business logic and opens no database.
2. **`desktop/` (Electron) stays the release build until cutover.**
3. **The renderer only draws.** TypeScript mappers and rules move into the Go core before a module is
   ported, so the GPUI client never re-implements them.
4. **The client is a Cargo workspace** with five kinds of crate and a fixed dependency direction:
   `fugue-kit` (theme and wrappers over GPUI Kit), `fugue-hostlink` (transport, trust checks, RPC
   allowlist), `fugue-store` (model entities per Host API module), `fugue-modules/*` (views) and
   `fugue-app` (frame, slots, windows, `main`). The layout and its rules are in `desktop-gpui-architecture`.
5. **Phases.**
   - **0. Foundation:** this ADR and the docs; the hostlink (FUG-383); the Cargo workspace split;
     structure tests.
   - **1. Accounts and Session:** Accounts first, as the template module; then Session (transcript,
     composer, real Send, approvals); then Inbox, approvals and vault unlock.
   - **2. Frame:** the 3x2 slot grid with drag and drop, multi-window, settings, command palette,
     quick open.
   - **3. Remaining modules, smaller first:** files, file editor, tasks, workitems, memory, workspace;
     then database, API client, SSH, ArgoCD. `desktop/` is removed after the last module.
6. **Cutover rule.** When Session, Inbox, Vault, Accounts and Settings reach parity, GPUI becomes the
   default build and Electron becomes the fallback. Parity is judged by the owner on screenshots and
   daily use, not by a golden suite. Phase 3 continues after cutover, and the fallback is removed only
   with `desktop/`.
7. **Test policy.** There are no UI tests and no golden suites for the GPUI client. The tests are
   structure tests that tighten the code shape: the crate graph, layering, where RPC paths may appear,
   lints and file size. Screenshots attached to the Linear issue are the UI evidence.
8. **ES-E01 is measured at every phase**, with the same method as the spikes (PSS from
   `smaps_rollup`), so a regression shows up in the phase that causes it.

## Evidence

Both spikes ran on the owner's Ubuntu GNOME Wayland machine with a real GPU, release build. PSS comes
from `/proc/<pid>/smaps_rollup`. The full numbers are in `desktop-gpui/README.md`.

- **FUG-379** (PR #514): the app frame idles at about 111 MiB PSS. The Electron shell alone measured
  about 209 MiB with no window.
- **FUG-380** (PRs #515 and #516), with a 10,000-item streaming transcript:
  - 18,293 frames in 5 minutes; frame interval p50 16.7 ms, p95 17.6 ms, longest 34 ms; 0 stalls
    while the window was visible;
  - PSS 85 to 95 MiB and flat over the run, with the item count held at 10,000;
  - time from `main` to the first paint call 235 to 364 ms;
  - idle CPU 0.03% of one core;
  - Vietnamese Telex through IBus with the Unikey engine passed the owner's checklist. fcitx5 and
    ibus-bamboo were not tested.
- **Budget:** `desktop-shell` section 7, ES-E01, is at most 1 GB PSS at full load. The spikes are a
  frame and a transcript, not a full client, so they show the cost at rest and per feature, not the
  final number. That is why ES-E01 is measured again at every phase.

## Consequences

- Two clients coexist from now until `desktop/` is removed. Both talk to the same Host API, so a proto
  change reaches both.
- The Rust toolchain (1.100 or newer) and the Linux dev packages for xkbcommon, wayland, xcb,
  fontconfig and Vulkan are needed on a developer machine. They are not needed in CI: GitHub workflows
  do not build `desktop-gpui/`, and the structure tests that guard it run without a Rust build.
  The first release build is slow (about 8 minutes cold), so the owner builds it locally.
- The Go core stays free of Rust and cgo. `desktop-gpui/` holds no Go, like `desktop/`.
- The supply chain changes from npm to crates.io. The lock has about 765 packages, includes weak-copyleft
  MPL-2.0 packages and no GPL-only ones; licences are reviewed when a dependency is added.
- The Kit is young and thinly documented; its quirks are recorded in `desktop-gpui/README.md` and in
  `desktop-gpui-architecture`.
- When `desktop/` is removed, ADR 0003 and `TestCoreNeverImportsDesktop` go with it.

## Cutover (2026-12-20, FUG-432)

The owner decided parity for Session, Inbox, Vault, Accounts and Settings and asked for the cutover.

- GPUI is the default desktop build: `task run` builds the host and `desktop-gpui/`, then starts the client
  (`task run:gpui` is an alias).
- Electron (`desktop/`) is the frozen fallback (FUG-407), started only by `task run:electron`, as a behaviour
  reference. It stays until `desktop/` is removed; nothing in it is fixed or extended.
- Phase 3 continues in `desktop-gpui/` (the terminal, the diff viewer and the rest of the modules).
- ES-E01 at full load is measured with `desktop-gpui/measure_full.sh` (method, proxy numbers and the owner's
  command are in `desktop-gpui/README.md`, "ES-E01 full load"). The figure of record comes from the owner's
  Wayland desktop.
