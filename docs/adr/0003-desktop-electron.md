# ADR 0003: The desktop client lives in `desktop/`, outside the Go modules

- **Status:** Accepted by the owner, 2026-12-01
- **Date:** 2026-12-01
- **Update 2026-12-18 (FUG-407):** the owner froze and dropped this client. `desktop/` stays as a behaviour reference only: `desktop.yml`, `beta.yml`, the TypeScript codegen and its structure tests are removed; decisions 3 to 5 below no longer run in CI. The rule that `desktop/` holds no Go stays.
- **Roadmap item:** E0a (FUG-136)
- **Design:** `desktop-shell` (ES-01, ES-02, ES-05, ES-08), `host-api`.

## Context

The desktop client moves from Gio (`ui/`, frozen for bug fixes only) to Electron. The new client is
TypeScript built with Bun, electron-vite and electron-builder. It has no Go code, no cgo and its own
dependency tree. ADR 0002 put `ui/` in a separate Go module for one reason: its cgo build must never
reach the core. The reason carries over; the form does not, because there is no Go module to make.

## Decision

1. **`desktop/` is a project of its own, next to `ui/`, and holds no Go.** It has its own
   `package.json`, lockfile and `bunfig.toml`. It is not part of the core module and not a second Go
   module. `TestCoreNeverImportsDesktop` fails the build if a Go file or a Go module appears under
   `desktop/`, so the core can never import it and the core build never depends on Node tooling.
2. **The boundary with the core is the Host API and nothing else.** The client talks to `fugue serve`
   over the unix socket with Connect and protobuf, as client kind `app`. It does not read the data
   directory except the discovery file the Go client also reads, and it opens no database. Business
   logic stays in the core.
3. **The wire contract is shared through `proto/`.** `buf generate` writes the TypeScript
   (protobuf-es, whose output also carries the Connect service descriptors) into
   `desktop/src/gen` and the Go code into `pkg/pb`, from one template. Generated code is committed
   and the `proto` gate fails when it is stale. A change to `proto/` therefore runs the `desktop`
   workflow too.
4. **`desktop/` gets its own CI workflow** (`desktop.yml`, quality-gates §9), triggered by changes to
   `desktop/` or `proto/`: frozen lockfile install, typecheck, Biome, Vitest and the build. The Go
   workflows are unchanged.
5. **The supply chain is closed in the project settings**: exact version pins, a seven-day minimum
   release age, a flat `node_modules`, and install scripts only for `electron`.

## Consequences

- The core stays free of cgo and Node, and a change in `desktop/` cannot break the Go gates.
- Two toolchains meet only at `proto/`, so a breaking proto change shows up in both workflows.
- When `ui/` is removed at the end of the migration, ADR 0002's UI rules and `TestCoreNeverImportsUI`
  go with it; `TestCoreNeverImportsDesktop` stays.
