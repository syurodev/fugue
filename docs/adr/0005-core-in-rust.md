# ADR 0005: The Fugue core moves from Go to Rust in `core/` (strangler pattern)

- **Status:** Accepted by the owner, 2026-12-23
- **Date:** 2026-12-23
- **Roadmap item:** FUG-565 (epic), FUG-566
- **Design:** `architecture`, `host-api`, `storage-security`, `decisions-and-validation` (D-37).

## Context

Fugue currently spans two implementation languages for its main runtime and client:

- **Client (`desktop-gpui/`):** Rust (`gpui` 0.3.0, `gpui-component` 1.0.0), roughly 42k lines,
  already the default desktop build since the 2026-12-20 cutover (ADR 0004).
- **Core (root Go module):** roughly 196k hand-written Go lines, plus ~60k generated lines in
  `pkg/pb` and ~215k test lines, backed by 27 `.proto` files under `proto/fugue/*/v1`, 41 SQL
  migrations under `internal/storage/migrations`, and 139 fixtures across `testdata/` directories.

ADR 0004 and `AGENTS.md` previously stated that the Go core stays unchanged and free of Rust while
only the desktop client moved to Rust. That kept the GPUI migration small and isolated. With GPUI
established as the default client, the owner decided to unify Fugue on a single language—Rust—by
migrating the core incrementally. This ADR records that decision and supersedes the "Go core stays"
and Go-only statements in ADR 0004 and `AGENTS.md`.

## Decision

1. **Move the core to Rust module by module (strangler pattern).** The Rust core lives in a
   standalone Cargo workspace at `core/`, separate from `desktop-gpui/`. Neither workspace depends on
   the other at the Cargo level; they meet only at the Host API wire contract (`proto/fugue/*/v1`).
2. **Directory naming convention (owner decision).** Crate directories under `core/crates/` omit the
   `fugue-` prefix, while Cargo package names keep the `fugue-` prefix to avoid namespace
   collisions across workspaces and registries:
   - Initial crates: `core/crates/rpc` (`fugue-rpc`), `core/crates/proto` (`fugue-proto`),
     `core/crates/hostd` (`fugue-hostd`), `core/crates/mcp-bridge` (`fugue-mcp-bridge`).
   - Subsequent crates follow the same convention: `platform`, `config`, `kernel`, `crypto`,
     `storage`, `codec`, `vault`, `domains/*`, and `app`.
3. **The Host API and proto contract do not change.** Connect over HTTP/2 on a Unix socket and all
   `proto/fugue/*/v1` schemas remain stable. `desktop-gpui/`, the Go `pkg/client` library, and the
   TUI continue working against either the Go host or the Rust host throughout the migration.
4. **`fugue serve` (`fugue-hostd`) stays a separate process.** Embedding the core directly inside the
   GPUI app process was compared and rejected: embedding ties the core's lifetime to the app
   window, loses the app-idle-grace model (where the host outlives transient window closes and stops
   gracefully after idle timeout), and loses multi-client sharing across `desktop-gpui/`, the CLI,
   and the TUI.
5. **Migration rules.**
   - **(a) Tune on the Rust side.** The SQLite and log optimisation tickets (`FUG-560`..`FUG-564`) are
     implemented in the Rust core (owner, 2026-12-24, `FUG-599`; this replaces "tune Go first"). The Go
     host keeps the production `fugue.db` until `fugue-hostd` serves the services that use it, so
     `FUG-561`, `FUG-563` and `FUG-564` reach the app only at that cutover. `FUG-562` is a shared SQL
     migration and applies to the Go host at once.
   - **(b) Pin and wrap dependencies.** Prefer stable, widely used crates and pin exact versions
     (`=`). Wrap each key external crate behind a thin Fugue-owned module—`fugue-rpc` for
     `connectrpc` + `buffa`/`buffa-types` + `hyper`/`hyper-util`/`http-body-util`, and `fugue-mcp-bridge` for `rmcp`—so pre-1.0 or
     third-party stacks can be swapped without touching domain or handler code.
     `FUG-567` enforces the workspace boundary and safety invariants:
     - `fugue-rpc` is the sole crate allowed to depend on `connectrpc`, `buffa`, `buffa-types`,
       `hyper`, `hyper-util`, and `http-body-util`.
     - `fugue-mcp-bridge` is the sole crate allowed to depend on `rmcp`.
     - Workspace lints mirror `desktop-gpui/`: `unsafe_code = "forbid"`, clippy denies for
       `unwrap_used`, `expect_used`, `todo`, `unimplemented`, and `dbg_macro`, and a 400-line cap
       per `.rs` file.
   - **(c) Prove parity before retiring Go.** Language-neutral vectors across `testdata/`
     directories and the black-box `cmd/fugue` verification drill prove each port per
     `docs/ports.md`. A Go module is retired only after its Rust replacement passes the same vectors
     and drill.
   - **(d) Sensitive module approval.** Ports of `crypto`, `vault`, and `sandbox` require the
     owner's explicit approval per `docs/ports.md`.
   - **(e) Authorization stays in host services.** Authorization rules are enforced identically in
     the Rust host services, never by a client or caller claims.
   - **(f) Dependency governance.** Every new Cargo dependency follows `docs/dependencies.md`
     (license allowlist and the `gate-change-approved` label when gate-defining files change).
6. **Storage spec binding.** `storage-security.mdx` (`journal_mode=DELETE`, `synchronous=FULL`,
   and "no WAL in v1") continues to bind the Rust storage layer until `FUG-564` explicitly changes
   that specification.

## Consequences and replaced text

- Two core implementations coexist temporarily during the strangler migration, sharing one wire
  contract (`proto/fugue/*/v1`), one migration sequence, and one set of `testdata/` vectors.
- `core/` and `desktop-gpui/` stay separate Cargo workspaces with separate `Cargo.lock` files so
  GUI dependencies never enter the host binary.
- Build and CI complexity increases temporarily until Go modules are retired.
- The following statements are superseded by this ADR (kept intact at their sources as history
  where noted):
  - `docs/adr/0004-desktop-gpui.md`, Context:
    > "The Go core and the Host API (`proto/fugue/*/v1`) do not change. Only the client does."
    The Host API still does not change; the Go core now moves to Rust in `core/` per this ADR.
  - `docs/adr/0004-desktop-gpui.md`, Decision 3:
    > "TypeScript mappers and rules move into the Go core before a module is ported, so the GPUI
    > client never re-implements them."
    Mappers and rules still belong in the core rather than the renderer; during migration they live
    in the owning host service (Go until ported, Rust once ported).
  - `docs/adr/0004-desktop-gpui.md`, Consequences:
    > "The Go core stays free of Rust and cgo. `desktop-gpui/` holds no Go, like `desktop/`."
    The Go module itself remains free of Rust and cgo, and `desktop-gpui/` holds no Go; however,
    the Fugue core is no longer permanently Go-only because it migrates to `core/`.
  - `AGENTS.md`, Project:
    > "Fugue by SynX is a local-first, all-in-one Go core."
    Replaced with wording reflecting the Go core's incremental move to Rust in `core/`.
  - `AGENTS.md`, Security invariants:
    > "Authorization is enforced in Go services, never by a client or the caller's claims."
    Replaced to say host services (Go today, Rust as modules move to `core/`).

## Alternatives considered

- **Keep Go permanently.** Rejected because it keeps two languages across Fugue (Rust in
  `desktop-gpui/`, Go in the core); the owner prefers one language across the product.
- **Embed the core in the GPUI process.** Rejected because it ties the core's lifetime to the app
  window, breaks the app-idle-grace model, and prevents multi-client sharing across `desktop-gpui/`,
  the CLI, and the TUI.
- **Big-bang rewrite.** Rejected because it removes the safety net of incremental parity checks,
  stalls daily use, and breaks black-box verification drills.
