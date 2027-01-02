# Dependencies

Every module that `go.mod` requires directly, and every module that provides a `tool`
directive, has a row here with a reason, a license and an approver. Licenses allowed without
asking: MIT, BSD-2-Clause, BSD-3-Clause, Apache-2.0, ISC; anything else needs the user's
approval (`quality-gates` §7). Modules that appear only as `// indirect` are covered by
`go-licenses check` and `govulncheck`, not by a row.

Changing this file needs the `gate-change-approved` label. `TestDependencyAllowlist` (F0.5)
checks it against `go.mod`.

## Modules

| Module | License | Reason | Approver | Enters |
| --- | --- | --- | --- | --- |
| `github.com/google/go-cmp` | BSD-3-Clause | Test comparisons (`quality-gates` §6) | user, ADR 0001 | F0.3 |
| `google.golang.org/protobuf` | BSD-3-Clause | Runtime of the generated message code; `protoc-gen-go` plugin | user, ADR 0001 | F0.7 |
| `connectrpc.com/connect` | Apache-2.0 | Connect runtime for the generated handlers; `protoc-gen-connect-go` plugin | user, ADR 0001 | F0.7 |
| `go.uber.org/goleak` | MIT | `TestMain` goroutine-leak check in every package | user, ADR 0001 | F0.3 |
| `golang.org/x/crypto` | BSD-3-Clause | Argon2id and XChaCha20-Poly1305 for `internal/crypto` | user, ADR 0001 | F1.1 |
| `modernc.org/sqlite` | BSD-3-Clause | Pure-Go SQLite driver for `internal/storage` | user, ADR 0001 | F1.3 |
| `golang.org/x/sys` | BSD-3-Clause | `flock` for `internal/storage`, `internal/process` and `pkg/client` host logs; `statfs`, peer credentials and landlock for `internal/sandbox` and `internal/hostapi` | user, ADR 0001 | F1.3 |
| `github.com/pelletier/go-toml/v2` | MIT | TOML encoding and decoding with DisallowUnknownFields for `internal/workspace` (WS-06) | user, Q-66 | F5.6a |
| `pgregory.net/rapid` | MPL-2.0 (approved: Q-06, tests only) | F2.2 property tests only; excluded from production imports; [license and provenance](third-party-licenses/rapid/README.md) | user, Q-06, 2026-11-02 | F2.2 |
| `github.com/santhosh-tekuri/jsonschema/v6` | Apache-2.0 | JSON Schema validation of task `output` against `output_schema` in `internal/teams` (OR-E03, Q-128) | owner, Q-128 | F11.3c |
| `go.yaml.in/yaml/v3` | MIT | YAML frontmatter and entry metadata encoding/decoding with KnownFields(true) for `internal/workspacememory` (`fugue-memory/1`, WM-06; dual MIT/Apache-2.0) | user (FUG-112) | FUG-112 |
| `github.com/fsnotify/fsnotify` | BSD-3-Clause | Directory watches for the open files of the editor (`internal/workspace` open-file watcher, FE-05); the kernel notifies instead of the host polling | owner (gate-change-approved, 2026-12-11) | FUG-264 |
| `github.com/jackc/pgx/v5` | MIT | PostgreSQL driver and `pgxpool` for `internal/database` (DB-02); the configuration is built as a struct, never as a DSN that holds the password; v5.13.0 is past CVE-2024-27304 (fixed in 5.5.4) | owner (gate-change-approved, 2026-12-13) | FUG-288 |
| `github.com/go-sql-driver/mysql` | MPL-2.0 (approved: FUG-288, owner 2026-12-13; used unmodified; per-module exception in the `task mod` license check, approved by owner 2026-12-13) | MySQL and MariaDB driver for `internal/database` (DB-02); built from a `mysql.Config` struct with LOCAL INFILE, cleartext and old-password authentication refused | owner (gate-change-approved, 2026-12-13) | FUG-288 |
| `golang.org/x/text` | BSD-3-Clause | `unicode/norm` NFC normalisation of text and path values the agent prefills in `internal/uiactions` (UIA-21); already in the module graph as an indirect dependency | PM under owner delegation (2026-12-13; label gate-change-approved to be added by the PM) | FUG-302 |
| `github.com/andybalholm/brotli` | MIT | Pure-Go Brotli (`br`) HTTP response decompression in `internal/apiclient` (api-client.mdx §5.2, API-E09) | PM pending | FUG-349 |
| `github.com/klauspost/compress` | BSD-3-Clause | Pure-Go Zstandard (`zstd`) HTTP response decompression in `internal/apiclient` (api-client.mdx §5.2, API-E09); already in the module graph as an indirect dependency | PM pending | FUG-349 |

## Dev tools (`tool` directives, not linked into the binary)

| Module | License | Reason | Approver | Enters |
| --- | --- | --- | --- | --- |
| `mvdan.cc/gofumpt` | BSD-3-Clause | Stricter `gofmt`; the same rules run inside golangci-lint | user, ADR 0001 | F0.3 |
| `golang.org/x/tools` | BSD-3-Clause | `deadcode`; later `go/analysis` for `fuguevet` | user, ADR 0001 | F0.3 |
| `golang.org/x/vuln` | BSD-3-Clause | `govulncheck` | user, ADR 0001 | F0.3 |
| `github.com/google/go-licenses` | Apache-2.0 | License policy check | user, ADR 0001 | F0.3 |
| `github.com/go-gremlins/gremlins` | Apache-2.0 | Mutation testing | user, ADR 0001 | F0.3 |
| `github.com/rhysd/actionlint` | MIT | Lint of the GitHub Actions workflows (`task actions`) | user, ADR 0001 (approved with PR review) | F0.6 |
| `github.com/go-task/task/v3` | MIT | `Taskfile.yml` runner, so every machine runs the same version | user, ADR 0001 | F0.3 |
| `github.com/bufbuild/buf` | Apache-2.0 | Proto lint, format, breaking-change check and code generation | user, ADR 0001 | F0.7 |

TypeScript generation uses the remote plugin `buf.build/bufbuild/es` (Apache-2.0), pinned by version in `proto/buf.gen.yaml`; it needs network access when `task generate` or `task proto` runs.

## Desktop (`desktop/package.json`, enters FUG-136)

Rows for the npm packages that `desktop/package.json` lists directly (D-35, desktop-shell ES-06 to ES-08). Every version is exact. The client is frozen (FUG-407): no test or CI job enforces the pins or the Bun settings any more, and the rows stay as a record of what the frozen tree uses. Transitive packages are covered by the lockfile and those settings, not by a row. The licenses allowed without asking are the same as for Go modules.

Add a row in the same PR that adds a package; this needs the `gate-change-approved` label like any change to this file.

| Package | Version | License | Reason | Approver | Enters |
| --- | --- | --- | --- | --- | --- |
| `@bufbuild/protobuf` | 2.16.0 | Apache-2.0 AND BSD-3-Clause | Runtime of the protobuf-es v2 message code generated into `desktop/src/gen` (ES-06) | owner, D-35 | FUG-136 |
| `@connectrpc/connect` | 2.3.0 | Apache-2.0 | Connect clients of the renderer over the MessagePort transport (ES-05) | owner, D-35 | FUG-136 |
| `@connectrpc/connect-node` | 2.3.0 | Apache-2.0 | h2c Connect transport of the `hostlink` utility process to the host socket (ES-05) | owner, D-35 | FUG-136 |
| `electron` | 45.4.1 | MIT | Desktop shell (D-35, ES-01); the only entry of `trustedDependencies` | owner, D-35 | FUG-136 |
| `electron-vite` | 6.0.0 | MIT | Build of main, preload, `hostlink` and renderer (ES-08) | owner, D-35 | FUG-136 |
| `electron-builder` | 26.18.0 | MIT | `.deb` and macOS packaging (ES-08) | owner, D-35 | FUG-136 |
| `vite` | 8.3.8 | MIT | Bundler under electron-vite (ES-08) | owner, D-35 | FUG-136 |
| `@vitejs/plugin-react` | 6.3.0 | MIT | React transform and React Compiler for the renderer build (ES-06) | owner, D-35 | FUG-136 |
| `typescript` | 5.9.3 | Apache-2.0 | Strict type checking (ES-06) | owner, D-35 | FUG-136 |
| `@types/node` | 24.19.2 | MIT | Types for main, preload and `hostlink` | owner, D-35 | FUG-136 |
| `@types/react` | 19.3.0 | MIT | Types for React | owner, D-35 | FUG-136 |
| `@types/react-dom` | 19.3.0 | MIT | Types for React DOM | owner, D-35 | FUG-136 |
| `react` | 19.3.1 | MIT | Renderer UI (ES-06) | owner, D-35 | FUG-136 |
| `react-dom` | 19.3.1 | MIT | Renderer UI (ES-06) | owner, D-35 | FUG-136 |
| `@tanstack/react-query` | 5.108.4 | MIT | Host data cache of `renderer/data` (ES-06, H-60 ER-06) | owner, D-35 | FUG-152 |
| `zustand` | 5.1.0 | MIT | View state stores (ES-06) | owner, D-35 | FUG-152 |
| `@tanstack/react-virtual` | 3.14.28 | MIT | Virtualized lists: transcript, inbox (ES-06) | owner, D-35 | FUG-142 |
| `@base-ui/react` | 1.9.0 | MIT | Headless primitives under `desktop/src/kit` only (ES-07) | owner, D-35 | FUG-141 |
| `@xyflow/react` | 13.0.3 | MIT | Pan, zoom and edges of read-only graphs (team tree, later graphs) under `desktop/src/kit` only (`GraphCanvas`) | owner | FUG-147 |
| `tailwindcss` | 4.3.5 | MIT | Styling from kit tokens (ES-07, H-60 §10) | owner, D-35 | FUG-141 |
| `@tailwindcss/vite` | 4.3.5 | MIT | Tailwind v4 integration for the renderer build | owner, D-35 | FUG-141 |
| `lucide-react` | 1.79.0 | ISC | Icons (ES-06) | owner, D-35 | FUG-141 |
| `vscode-symbols` (Symbols) | bundled path data | MIT | File and folder type icons (`desktop/src/kit/fileIconData.ts`, `LICENSE-symbols.txt`) | owner | FUG-249 |
| `shiki` | 4.6.0 | MIT | Syntax tokens in a Web Worker only, never on the main thread (DA-03, H-60 ER-13) | owner, D-35 | FUG-143 |
| `streamdown` | 2.8.0 | Apache-2.0 | Block-wise markdown of the transcript; raw HTML off, link and image prefix allowlist (H-60 ER-13) | owner, D-35 | FUG-143 |
| `katex` | 0.19.1 | MIT | Math rendering of `$...$` and `$$...$$` in transcript markdown, markup generated from TeX with `trust` off (FUG-202) | owner approval pending | FUG-202 |
| `remark-math` | 6.0.0 | MIT | Parses `$$` math blocks and inline `$$` in transcript markdown (FUG-202) | owner approval pending | FUG-202 |
| `rehype-katex` | 7.0.1 | MIT | Renders math nodes with KaTeX after sanitize; parsed with Parse5, not a DOM, to stay inside the CSP (FUG-202) | owner approval pending | FUG-202 |
| `mermaid` | 12.4.0 | MIT | Mermaid fence preview, loaded lazily, `securityLevel: "strict"`, SVG mounted through the CSSOM under the CSP (FUG-202; 12.4.1 is under the 7-day release age) | owner approval pending | FUG-202 |
| `class-variance-authority` | 0.7.1 | Apache-2.0 | Variant classes of the shadcn registry items in `kit/` (H-60 ER-14) | owner, D-35 | FUG-143 |
| `clsx` | 2.1.1 | MIT | Class joining of the merging `cn` used by shadcn registry items | owner, D-35 | FUG-143 |
| `tailwind-merge` | 3.7.1 | MIT | Class conflict merging of the merging `cn` used by shadcn registry items | owner, D-35 | FUG-143 |
| `@shadcn/react` | 0.3.1 | MIT | Unstyled questionnaire primitive behind `kit/questionnaire.tsx` (H-60 ER-14) | owner, D-35 | FUG-144 |
| `vitest` | 5.1.1 | MIT | Unit and integration tests | owner, D-35 | FUG-136 |
| `@playwright/test` | 1.65.1 | Apache-2.0 | Electron end-to-end tests and light/dark goldens | owner, D-35 | FUG-141 |
| `@biomejs/biome` | 2.6.8 | MIT OR Apache-2.0 | Lint and format, including the restricted-import rules of H-60 §11 | owner, D-35 | FUG-136 |
| `@number-flow/react` | 0.6.2 | MIT | Rolling digits for the context window pill and popover under `desktop/src/kit` only (`AnimatedNumber`); honors `prefers-reduced-motion`; depends on `number-flow` and `esm-env`, no install scripts | owner (requested 2026-12-08) | FUG-226 |
| `@codemirror/state` | 6.7.6 | MIT | Editor state, transactions and the document model of the File slot editor (`desktop/src/kit/codeEditor` only) | owner (approved 2026-12-12) | FUG-265 |
| `@codemirror/view` | 6.44.2 | MIT | The editor view of the File slot lite editor; mounted only when a tab enters Edit, in a lazy chunk (`desktop/src/kit/codeEditor` only) | owner (approved 2026-12-12) | FUG-265 |
| `@codemirror/commands` | 6.11.2 | MIT | Default key bindings and undo history of the File slot editor (no vim or other keymap packs, FE-16) | owner (approved 2026-12-12) | FUG-265 |
| `@codemirror/language` | 6.13.1 | MIT | Syntax highlighting host and language pack matching by file name; colours come from theme syntax tokens only | owner (approved 2026-12-12) | FUG-265 |
| `@codemirror/language-data` | 6.5.2 | MIT | The language list; each pack is a dynamic import, loaded by file extension on demand | owner (approved 2026-12-12) | FUG-265 |
| `@codemirror/search` | 6.7.3 | MIT | Find and replace query engine and match marking; the find bar itself is built from kit controls | owner (approved 2026-12-12) | FUG-265 |
| `@codemirror/merge` | 6.13.0 | MIT | Side-by-side Compare for a file that changed on disk under unsaved edits (FE-05, file editor §4.3) | owner (approved 2026-12-12) | FUG-265 |
| `@codemirror/autocomplete` | 6.20.4 | MIT | `closeBrackets` and its key bindings for the File slot editor; the completion popup is used for `.sql` files only (FUG-293), and by the WHERE bar of the table workbench | owner (approved 2026-12-12) | FUG-265 |
| `@codemirror/lang-sql` | 6.10.0 | MIT | SQL dialects (`PostgreSQL`, `MySQL`), keyword and table and column completion from the host's `CompletionSnapshot` for `.sql` files in the File slot editor (`desktop/src/kit/codeEditor` only); already in the lockfile through `@codemirror/language-data`, now a direct dependency (database.mdx DB-02) | owner (approved 2026-12-13) | FUG-293 |
| `@lezer/highlight` | 1.2.5 | MIT | Highlight tags mapped to the theme's `--syntax-*` tokens for the editor | owner (approved 2026-12-12) | FUG-265 |
| `happy-dom` | 21.0.4 | MIT | DOM environment for the vitest component tests (`*.test.tsx`, selected per file with `// @vitest-environment happy-dom`; the default stays node) | owner (approved 2026-12-12) | FUG-207 |

## Pinned outside `go.mod`

| Tool | License | Pin | Why not a `tool` directive |
| --- | --- | --- | --- |
| `github.com/golangci/golangci-lint/v2` | GPL-3.0 (run as a program, never linked) | `GOLANGCI_LINT_VERSION` in `Taskfile.yml` | Its module graph is large and moves with the Go release; it runs as a program through `go run <module>@<version>`. Running a GPL tool does not make this repository GPL. ADR 0001 names this pin; the license is outside the allowed list, so it needs the user's explicit approval in review of this file. |

## Desktop GPUI (`desktop-gpui/Cargo.toml`)

Only the crates added for a ticket that names them here; the rest of that workspace is not listed yet. Changing this table requires the `gate-change-approved` label.

| Crate | Version | License | Reason | Approver | Enters |
| --- | --- | --- | --- | --- | --- |
| `markdown` | `=1.0.0` | MIT | The parser the Kit's Markdown view builds: `crates/fugue-docview` asks it how deep a document nests and where its top-level blocks are; already locked by `gpui-component` | owner, 2026-12-30 | FUG-496 |

## GPUI client grammars (`desktop-gpui/Cargo.toml`, FUG-705)

The tree-sitter grammars behind the colours of code, taken as features of `gpui-component`, which asks for a compatible version of each (`desktop-gpui/Cargo.lock` holds the other eight at theirs), but for bash and YAML, whose releases there stop the process on some texts: those two are direct dependencies pinned with `=`, registered in `ui-kit/src/grammars.rs`. All compile C through `cc` and run in the client's process, so a block is bounded in size and time (`ui-kit/src/code_colors.rs`) and a file of the Code slot is parsed in a child process that is killed at its limits (`fugue-native/src/colour.rs`). The four older features (go, python, rust, typescript) and `tree-sitter-json` are MIT too.

| Crate | Version | License | Reason | Approver | Enters |
| --- | --- | --- | --- | --- | --- |
| `tree-sitter` | `0.27.3` | MIT | The Kit's own runtime, named by `ui-kit` to run a highlight query that stops at a deadline; already in the build | owner, 2026-12-31 | FUG-714 |
| `tree-sitter-bash` | `0.25.1` | MIT | Shell; newer than the Kit's 0.23.3, which overflows on here-documents | owner, FUG-705 | FUG-705 |
| `tree-sitter-css` | `0.23.2` | MIT | CSS | owner, FUG-705 | FUG-705 |
| `tree-sitter-html` | `0.23.2` | MIT | HTML | owner, FUG-705 | FUG-705 |
| `tree-sitter-java` | `0.23.5` | MIT | Java | owner, FUG-705 | FUG-705 |
| `tree-sitter-javascript` | `0.23.1` | MIT | JavaScript and JSX; TSX builds on it | owner, FUG-705 | FUG-705 |
| `tree-sitter-lua` | `0.4.1` | MIT | Lua | owner, FUG-705 | FUG-705 |
| `tree-sitter-md` | `0.5.4` | MIT | Markdown, block and inline | owner, FUG-705 | FUG-705 |
| `tree-sitter-sequel` | `0.3.13` | MIT | SQL | owner, 2026-12-30 | FUG-705 |
| `tree-sitter-toml-ng` | `0.7.0` | MIT | TOML | owner, FUG-705 | FUG-705 |
| `tree-sitter-yaml` | `0.8.0` | MIT | YAML; newer than the Kit's 0.7.2, which aborts on deep nesting | owner, FUG-705 | FUG-705 |

## Core Rust (`core/Cargo.toml`, enters FUG-567)

Rows for every direct crate declared in `core/Cargo.toml`. Every version is pinned with `=` and locked by `core/Cargo.lock`. Changing this table requires the `gate-change-approved` label.

| Crate | Version | License | Reason | Approver | Enters |
| --- | --- | --- | --- | --- | --- |
| `connectrpc` | `=0.10.0` | Apache-2.0 | ConnectRPC server runtime and, from FUG-569, its Unix socket client (features `gzip`, `json`, `server`, `client` only), isolated behind `crates/rpc` and generated code in `crates/proto` | owner, FUG-565 / FUG-567 | FUG-567 |
| `connectrpc-build` | `=0.10.0` | Apache-2.0 | Build-time ConnectRPC code generation in `crates/proto/build.rs` | owner, FUG-565 / FUG-567 | FUG-567 |
| `buffa` | `=0.9.2` | Apache-2.0 | Protobuf runtime for generated Host API v1 messages in `crates/proto` and `crates/rpc` | owner, FUG-565 / FUG-567 | FUG-567 |
| `buffa-types` | `=0.9.2` | Apache-2.0 | Protobuf well-known types (with `json` feature) for `crates/proto` and `crates/rpc` | owner, FUG-565 / FUG-567 | FUG-567 |
| `protox` | `=0.9.1` | MIT OR Apache-2.0 | Pure-Rust protobuf compiler used in `crates/proto/build.rs` | owner, FUG-565 / FUG-567 | FUG-567 |
| `hyper` | `=1.13.1` | MIT | HTTP connection driver of the Unix socket server in `crates/rpc`; `connectrpc`'s own loop cannot bound what an unread stream holds or close an unused connection | owner (gate-change-approved, 2026-12-24) | FUG-570 |
| `http-body-util` | `=0.1.5` | MIT | Makes the one body error `connectrpc` answers with `resource_exhausted`, for the server-wide request budget in `crates/rpc`; already locked by `connectrpc` | owner (`gate-change-approved`, 2026-12-24) | FUG-570 |
| `tokio` | `=1.55.0` | MIT | Async runtime and Unix-socket I/O foundation for `crates/rpc`; `process` and `signal` features: spawning and `SIGCHLD` in `crates/process` | owner, FUG-565 / FUG-567 | FUG-567, FUG-616 |
| `http` | `=1.6.0` | MIT OR Apache-2.0 | URI and header types of the Unix socket client in `crates/rpc`; already locked by `connectrpc` | owner, FUG-565 / FUG-569 | FUG-569 |
| `hyper-util` | `=0.1.22` | MIT | Tokio adapters and graceful-shutdown trait of the server connection driver in `crates/rpc`, and the `TokioIo` adapter that hands the trust-checked socket to `connectrpc` | owner, FUG-565 / FUG-569; server use: owner (gate-change-approved, 2026-12-24) | FUG-569, FUG-570 |
| `tower` | `=0.5.3` | MIT | `service_fn` connector that runs the socket trust checks before HTTP/2; already locked by `connectrpc` | owner, FUG-565 / FUG-569 | FUG-569 |
| `rmcp` | `=3.16.0` | Apache-2.0 | MCP Rust SDK (`server`, `transport-io`, default features off) isolated behind `crates/mcp-bridge` | owner, FUG-565 / FUG-567 | FUG-567 |
| `rustix` | `=1.1.7` | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | Safe `poll` (`event` feature) by which `crates/mcp-bridge` sees stdin hang up without reading it; already locked; `fs` and `process` features: the descriptor-relative, no-follow opens, `fstatfs` and `geteuid` of `crates/storage`, without `unsafe`; `process` feature also: the signals, process groups and pidfd of `crates/process`, and, with `fs`, the descriptor-relative path resolution and file replacement of `crates/workspace`; `time` feature: the time since boot of request deadlines in `crates/interaction` (FUG-623); `process` feature also: the open file limit of `crates/platform` (FUG-659); `net` feature, tests only: the socket buffer sizes of `crates/rpc` and `crates/mcp-bridge`; in `crates/hostd`, `process`: the `setsid` of a host the app starts, and `event`: the `poll` by which its log never waits for stderr (FUG-629); `statvfs` in `crates/storage`, for the room the copy before the first write needs (FUG-629) | owner, FUG-565 / FUG-569; pending `gate-change-approved` for the new use | FUG-569, FUG-603, FUG-616 |
| `serde` | `=1.0.230` | MIT OR Apache-2.0 | Serialization traits for `ErrorCode`/`ErrorDetail` and generated proto JSON support | owner, FUG-565 / FUG-567 | FUG-567 |
| `serde_json` | `=1.0.157` | MIT OR Apache-2.0 | JSON encoding/decoding of ConnectRPC error details in `crates/rpc`, generated proto support and, with `raw_value` and `preserve_order`, the pass-through of MCP arguments and tool schemas in `crates/mcp-bridge`; `float_roundtrip` so that `crates/vendorstore` reads a stored float exactly as Go wrote it; the missing-roots column of `crates/workspace` | owner, FUG-565 / FUG-567 | FUG-567 |
| `base64` | `=0.22.1` | MIT OR Apache-2.0 | Base64 encoding/decoding of structured `ErrorDetail` payloads in `crates/rpc` and PEM decoding of TLS client keys in `crates/database` | owner, FUG-565 / FUG-567; `crates/database` pending `gate-change-approved` | FUG-567, FUG-731 |
| `futures` | `=0.3.34` | MIT OR Apache-2.0 | `Stream` trait boundary exposed as `EventStream` in `crates/rpc` | owner, FUG-565 / FUG-567 | FUG-567 |
| `thiserror` | `=2.0.21` | MIT OR Apache-2.0 | `Error` derives of the typed errors in `crates/platform`; `buffa` and `connectrpc` share the locked version. Not the days-old 2.0.24. Compared: `anyhow` (opaque errors, no stable codes), `snafu` (less used), hand-written impls | pending `gate-change-approved` | FUG-600 |
| `tokio-util` | `=0.7.20` | MIT | `CancellationToken` and `TaskTracker` (`rt`) of the task supervisor in `crates/platform`; already locked by `connectrpc`. Compared: `tokio::task::JoinSet` (keeps results until reaped), hand-written tracking | pending `gate-change-approved` | FUG-600 |
| `getrandom` | `=0.4.4` | MIT OR Apache-2.0 | Operating system random source of the identifier port in `crates/platform`; already locked. Compared: `rand` (generators and distributions nothing needs) | pending `gate-change-approved` | FUG-600 |
| `uuid` | `=1.29.3` | Apache-2.0 OR MIT | Version 7 layout and parsing of identifiers in `crates/platform` (`std` only, time and bits are passed in); `rmcp` shares the locked version. Not the days-old 1.30.0. Compared: `uuid7` (little used), hand-written layout | pending `gate-change-approved` | FUG-600 |
| `zeroize` | `=1.9.2` | Apache-2.0 OR MIT | Wipes `Secret` on drop in `crates/platform` and the matcher of known values in `crates/secrets` (FUG-640). Compared: `secrecy` (built on it; converting a `String` can leave an unwiped copy) | pending `gate-change-approved` | FUG-600 |
| `regex` | `=1.13.2` | MIT OR Apache-2.0 | The secret key pattern of the Go host in `crates/platform` (`std`, `unicode-case` only). Compared: `regex-lite` (no Unicode case folding, so it would mask less than Go), a hand-written matcher. `crates/transcript` adds `unicode-gencat` for the Unicode letter and digit classes of its command titles, and `crates/secrets` (FUG-640) uses it for the token and assignment patterns; `crates/workspace` uses it for ignore patterns and configuration secret checks; no new crate | pending `gate-change-approved`, also for the new use | FUG-600, FUG-619 |
| `argon2` | `=0.5.3` | MIT OR Apache-2.0 | Argon2id of `crates/crypto` (`alloc`, `zeroize` only). RustCrypto, released January 2024, no RustSec advisory. Not 0.6.0 (August 2026, a new API line). Compared: `rust-argon2` (does not wipe its memory), `orion` (Argon2 arrived in a young API line, small user base), `aws-lc-rs` and `ring` (no Argon2) | pending `gate-change-approved` | FUG-601 |
| `chacha20poly1305` | `=0.10.1` | Apache-2.0 OR MIT | XChaCha20-Poly1305 of `crates/crypto` (`alloc` only). RustCrypto, the long-used line, audited by NCC Group, no RustSec advisory. Not 0.11.0 (June 2026). Compared: `ring` and `aws-lc-rs` (no XChaCha20), `orion` (small user base, its own envelope API), `dryoc` (young, 2.x released in 2026), `sodiumoxide` (deprecated, C library) | pending `gate-change-approved` | FUG-601 |
| `poly1305` | `=0.8.0` | Apache-2.0 OR MIT | Not called: named to turn on its `zeroize` feature for the MAC state, which `chacha20poly1305` leaves off; already in its graph | pending `gate-change-approved` | FUG-601 |
| `rusqlite` | `=0.41.1` | MIT | SQLite of `crates/storage` (`bundled`: SQLite 3.54.1, public domain, with FTS5, built by `libsqlite3-sys` 0.39, MIT; `cache`: the prepared statement cache of the `crates/vendorstore` append path, which adds `hashlink`, MIT OR Apache-2.0; `backup`: the SQLite online backup by which `crates/storage` copies the database before the first write, no new crate, FUG-629). 0.41 is the first line without RUSTSEC-2026-0459 (every earlier bundled SQLite is affected); not 0.42 to 0.44, under seven weeks old. Compared: `sqlx` (async pool and macros, its own migration table format), `diesel` (ORM), `sqlite` (little used) | pending `gate-change-approved` | FUG-603 |
| `include_dir` | `=0.7.4` | MIT | Embeds `internal/storage/migrations/*.sql`, the one source of the schema for both hosts, in `crates/storage`. Compared: `rust-embed` (runtime reads in debug builds), hand-listed `include_str!` (a new migration can be forgotten) | pending `gate-change-approved` | FUG-603 |
| `proptest` | `=1.12.0` | MIT OR Apache-2.0 | Property tests of the group-commit writer in `crates/vendorstore`, of the shell reader in `crates/shellrules` and of path resolution in `crates/workspace` (dev only, `std` feature: no forking). Released 2026-10-10. Compared: `quickcheck` (weaker shrinking), a hand-written random loop | pending `gate-change-approved` | FUG-604 |
| `libproc` | `=0.15.0` | MIT | macOS only: the process table and process start time of `crates/process` (`proc_listpids`, `PROC_PIDT_SHORTBSDINFO`/`BSDInfo`) without `unsafe`, which the workspace forbids. Its build step uses `bindgen` (BSD-3-Clause) and needs libclang on a Mac. Compared: `darwin-libproc` 0.2.0 (no release since 2020, its `memchr ~2.3` pin does not resolve), `sysinfo` (start time in whole seconds, so not the token Go records), hand-written FFI (needs `unsafe`) | pending `gate-change-approved` | FUG-616 |
| `toml` | `=0.8.23` | MIT OR Apache-2.0 | Reads and writes `fugue.toml` and `config.toml` in `crates/workspace` (`parse`, `display` only). The long-used line, TOML 1.0 as the Go host reads it. Not 1.x, which accepts TOML 1.1. Compared: `toml_edit` (keeps comments, but the port patches lines as Go does), `basic-toml` (archived). Advisories: none filed for the crate in RustSec (checked 2026-12-25) | pending `gate-change-approved` | FUG-624 |
| `sha2` | `=0.10.9` | MIT OR Apache-2.0 | SHA-256 of configuration files and file contents in `crates/workspace`. RustCrypto, on the `digest` line the crypto crate already uses. Not 0.11 (a new API line). Compared: `ring` and `aws-lc-rs` (C code for one hash). Advisories: RUSTSEC-2021-0100 affects 0.9.7 only; nothing open for 0.10.9 (checked 2026-12-25) | pending `gate-change-approved` | FUG-624 |
| `notify` | `=8.2.0` | CC0-1.0 | Directory watches for the open files of the editor in `crates/hostd` (inotify on Linux, FSEvents on macOS; brings `inotify` and `inotify-sys`, ISC, `fsevent-sys`, MIT, and `walkdir`, `same-file`, `notify-types`; only `services/workspace/notice.rs` uses it), as `fsnotify` does for the Go host. The kernel notifies instead of the host polling. Not 9.0.0 (2026-11-21, already locked by `desktop-gpui` through `gpui-component`): it adds `xxhash-rust`, BSL-1.0, a second license outside the allowed list; 9.0.1 (2026-12-19) has the same. Compared: `inotify` alone (Linux only), a poll of every file (CPU while idle). Advisories: no RustSec page for the crate (checked 2026-12-26) | owner, 2026-12-26: CC0-1.0 approved, though it is not on the allowed list; the change to this file needs `gate-change-approved` | FUG-625 |
| `toml_edit` | `=0.22.27` | MIT OR Apache-2.0 | The byte spans by which `crates/workspace` names the line and column of a fault in a configuration (`parse` only); already locked by `toml`. Compared: `toml` alone (no spans of values in this line), a second scanner of our own. Advisories: no RustSec page for the crate (checked 2026-12-26) | pending `gate-change-approved` | FUG-625 |
| `unicode-general-category` | `=1.1.0` | Apache-2.0 | General category of a character (Unicode 16) for what an approval card escapes (`crates/approvalcard`) what a prefilled value may hold (`crates/uiactions`) and what an option label is compared without (`crates/interaction`); already locked by `rmcp`. A code point newer than its tables counts as unassigned and is escaped. No RustSec advisory (checked 2026-12-26). Compared: `regex` with `unicode-gencat` and `unicode-bool` (widens the features of the shared `regex`), `icu_properties` (a large data set for three questions) | pending `gate-change-approved` | FUG-623 |
| `unicode-bidi` | `=0.3.18` | MIT OR Apache-2.0 | The bidirectional class of a character (Unicode 16): right-to-left letters are escaped on a card (`crates/approvalcard`). No RustSec advisory (checked 2026-12-26). Compared: `icu_properties` (large), hand-written ranges (they go stale) | pending `gate-change-approved` | FUG-623 |
| `unicode-script` | `=0.5.8` | MIT OR Apache-2.0 | The script of a letter (Unicode 17), for the mixed-script warning of a card (`crates/approvalcard`). Not the weeks-old 0.5.9. No RustSec advisory (checked 2026-12-26). Compared: `unicode-security` (its confusable rules differ from the Go host's), `icu_properties` | pending `gate-change-approved` | FUG-623 |
| `unicode-normalization` | `=0.1.26` | (MIT OR Apache-2.0) AND Unicode-3.0 | NFC of a value an agent prefills (`crates/uiactions`), as `golang.org/x/text` does for the Go host, and of an option label before two are compared (`crates/interaction`); already locked by `rmcp`. Unicode-3.0 is the licence of the Unicode data tables. No RustSec advisory (checked 2026-12-26). Compared: `icu_normalizer` (large) | owner, 2026-12-26, the Unicode-3.0 licence included | FUG-623 |
| `russh` | `=0.66.2` | Apache-2.0 | The SSH client of `crates/hostd` (FUG-671), and in its tests the server they connect to; also decrypts encrypted PKCS#8 and OpenSSH TLS client private keys in `crates/database` (FUG-731). Features `aws-lc-rs` (already locked), `cipher-aes-ctr`, `cipher-aes-gcm`, `kex-dh`, `kex-ecdh`, `kex-mlkem`, `key-ecdsa`, `key-rsa`, `key-encryption`, `hash-sha1` only; 99 new lock entries, among them a second line of the RustCrypto base crates. Its keys are `ssh-key`, held at 0.7.0 by the lock. Not 0.67.x: 0.67.1 is of 2026-12-22, seven days after 0.66.2, and the owner approved 0.66.2. Of the nine advisories of russh's own list fixed in 0.67.0, GHSA-2g9f-8rqf-xc75 applies (low: a re-key does not check the host key again; changing it there needs the session keys); GHSA-m769-ww2m-fh88 (server-opened channels) and GHSA-m368-c43x-645j (GSSAPI replies) are not reachable, every such callback refuses and GSSAPI is never asked for; GHSA-3fp6-2rcf-ph5j, GHSA-p6g7-g6hw-gpm6, GHSA-h769-3ghw-f874, GHSA-c6fw-gjqj-hgrh and GHSA-hh72-x7wx-rm77 are of the server, which runs only in tests; GHSA-q782-5534-g9rm is of `russh-config`, not a dependency. Compared: `ssh2` (binds libssh2, C) and `openssh` (runs the `ssh` program, which reads the user's configuration and executes what it says) | owner, 12:55 on 2026-12-27; `crates/database` pending `gate-change-approved` | FUG-671, FUG-731 |
| `sha1` | `=0.11.0` | MIT OR Apache-2.0 | The digest of the hashed host names (`\|1\|`) of `known_hosts` in `crates/hostd`; already locked by `russh` | owner, 2026-12-27 | FUG-671 |
| `hmac` | `=0.13.0` | MIT OR Apache-2.0 | HMAC of the same names; already locked by `russh` | owner, 2026-12-27 | FUG-671 |

Not taken for `crates/shellrules` and `crates/workspace` (FUG-624):

- `shlex`, `shell-words`, `conch-parser`, `yash-syntax` and `tree-sitter-bash` for the shell rules. The
  first two split words and do not report operators or expansions. A full parser accepts constructs the
  rules would then have to understand. The port reads a small whitelist and asks about everything else.
- `ignore` and `globset` for the ignore rules: they read more of gitignore than the Go host, and walk
  paths, not descriptors.
- `cap-std` for confinement: it does not report the identity of each directory passed through, which
  the protected-directory checks need.
- `notify`: the host port wires the watcher; it is taken there, see its row.

| `ureq` | `=3.5.2` | MIT OR Apache-2.0 | The blocking HTTP/1.1 client of `crates/remoteimage` (`rustls-no-provider`, `platform-verifier`; no cookies, no gzip). Its resolver is replaceable, so only checked addresses are connected to. Released 2026-11-12, no RustSec advisory. Compared: `reqwest` and `hyper` with a connector (hyper is isolated to `crates/rpc`; more code to bound), `attohttpc` (no resolver hook), a hand-written client | pending `gate-change-approved` | FUG-620 |
| `rustls` | `=0.23.49` | Apache-2.0 OR ISC OR MIT | TLS of `crates/remoteimage` with the `aws-lc-rs` provider, rustls's default, which has the post-quantum key exchange the Go host offers (`std`, `tls12`; builds C, adds `aws-lc-sys`, ISC and OpenSSL-style licences); brings `rustls-platform-verifier` for the system trust roots, as the Go host uses them. Compared: the `ring` provider (deprecated in this release: no post-quantum), `native-tls` (OpenSSL at run time) | pending `gate-change-approved` | FUG-620 |
| `rcgen` | `=0.14.10` | MIT OR Apache-2.0 | Dev only: the certificate of the loopback TLS server in the tests of `crates/remoteimage` and the generated certificate chains in the tests of `crates/database` (FUG-672), so no private key is committed. Not the weeks-old 0.14.11 and 0.14.12 | pending `gate-change-approved` | FUG-620, FUG-672 |
| `image` | `=0.25.10` | MIT OR Apache-2.0 | Decode, scale down, crop and encode of attached images in `crates/imagework` (no default features; `png`, `jpeg`, `gif`, `webp`), the version and formats `desktop-gpui` already has. Every decode has explicit limits and follows the header check of `crates/imagehdr`. Compared: `png` and `zune-jpeg` by themselves (no GIF, WebP, EXIF orientation or common pixel type), a resize crate (the area average of `image` needs no working copy) | owner, FUG-703 | FUG-703 |
| `jiff` | `=1.1.1` | Unlicense OR MIT | The host time zone behind the clock labels of `crates/hostd` transcript rows (`std`, `tz-system`, `tzdb-zoneinfo` only: no bundled zone data). Already in the lock file through `rmcp`. Released 2026-12-09, no RustSec advisory. Compared: `chrono` (would be a second date library), reading `/etc/localtime` by hand | pending `gate-change-approved` | FUG-620 |
| `yaml-rust2` | `=0.13.2` | MIT OR Apache-2.0 | The YAML events of an import file in `crates/memory` (no default features: no encoding detection). The crate builds the document itself, so an alias, an anchor, a tag, a second document or deeper nesting is refused at the event. Its own encoder writes what Go's `go.yaml.in/yaml/v3` writes. Released 2026-11-21. Brings `arraydeque` (MIT/Apache-2.0); `hashlink` is already locked. No advisory in OSV (RustSec) for either (checked 2026-12-26) | owner, FUG-627 | FUG-627 |
| `similar` | `=2.7.0` | Apache-2.0 | Line diff of an open file against its turn baseline in `crates/hostd` (Myers over line slices with a deadline; no default features, no dependencies of its own), the version `desktop-gpui` already locks. Compared: `imara-diff` (would be a second diff library in the repository), `diffy` (text patches, no deadline), Myers by hand | owner, 2026-12-30 | FUG-496 |
| `postgres-protocol` | `=0.6.13` | MIT OR Apache-2.0 | PostgreSQL v3 wire message encoding/decoding and SCRAM-SHA-256 / SCRAM-SHA-256-PLUS / MD5 authentication helpers in `crates/database`; the connection loop is ours (no `tokio-postgres` or `sqlx`) | owner, FUG-672 (gate-change-approved pending) | FUG-672 |
| `tokio-rustls` | `=0.26.4` | MIT OR Apache-2.0 | Async TLS stream wrapper over `rustls` (`default-features = false`, `tls12` only, using `aws-lc-rs` from `rustls`) for `crates/database` | owner, FUG-672 (gate-change-approved pending) | FUG-672 |
| `rustls-native-certs` | `=0.8.5` | Apache-2.0 OR ISC OR MIT | Loads the system trust store per test for `crates/database` TLS verification (no `rustls-platform-verifier`) | owner, FUG-672 (gate-change-approved pending) | FUG-672 |
| `mysql_common` | `=0.38.2` | MIT OR Apache-2.0 | MySQL/MariaDB protocol primitives, capability flags, scramble helpers (`mysql_native_password`, `caching_sha2_password`, `client_ed25519`) and RSA-OAEP SHA-1 encryption for `crates/database` (`default-features = false`, `features = ["client_ed25519"]`; no `mysql`, `mysql_async` or `sqlx`). Adds `btoi` 0.5.0 and `saturating` 0.1.0 | owner, FUG-672 (gate-change-approved pending) | FUG-672 |
| `flate2` | `=1.1.11` | MIT OR Apache-2.0 | Pure-Rust backend (`default-features = false`, `features = ["rust_backend"]`) selected for `mysql_common`, which depends on `flate2` with no default backend; already locked in `core/Cargo.lock` | owner, FUG-672 (gate-change-approved pending) | FUG-672 |
| `aws-lc-rs` | `=1.20.0` | ISC AND (Apache-2.0 OR ISC) | Decrypts legacy `Proc-Type: 4,ENCRYPTED` PEM client keys (AES-128/192/256-CBC) in `crates/database` (FUG-731), and generates RSA key pairs and decrypts OAEP SHA-1 payloads in `crates/database` tests (already locked by `rustls`, no private key committed) | owner, FUG-672; runtime use pending `gate-change-approved` | FUG-672, FUG-731 |
| `md-5` | `=0.11.0` | MIT OR Apache-2.0 | RustCrypto MD5 (`default-features = false`, `features = ["zeroize"]`) for OpenSSL `EVP_BytesToKey` key derivation when decrypting legacy `Proc-Type: 4,ENCRYPTED` PEM client keys in `crates/database`; already locked in `core/Cargo.lock` | pending `gate-change-approved` | FUG-731 |

`crates/snapshot` (FUG-622) declares no crate of its own: it uses the workspace's `tokio` (`process`
for the git it runs), `rustix` (`fs`: no-follow opens and the walk of the work tree, the lock of a clean-up; `process`: process
groups),
`sha2` (the directory key), `futures`, `zeroize` and `regex` (`unicode-gencat`: the characters a notice
escapes in a file name), and in tests `serde`, `serde_json` and `base64`.
Pending `gate-change-approved` for these uses. Snapshots, diffs and added lines come from the installed
`git`, as in the Go host. Not taken:

- `gix` and `git2`: the trees, the diff and the line counts must be those of the Go host, on a shadow
  repository either host reads; `git2` also brings the libgit2 C library under GPL-2.0 with a linking
  exception, outside the allowed licences.
- `similar` and `imara-diff`: they diff two texts, and git already diffs the two trees, without reading
  an unchanged file.
- `ignore` for the walk: `git ls-files` compares each file with the index, so an unchanged file is not
  read.

`crates/memory` (FUG-627) declares `yaml-rust2` (above) and uses the workspace's `regex`, `serde`,
`serde_json`, `tokio` and `unicode-general-category`, and `sha2` in tests. Not taken:

- `serde_yaml` (archived) and its forks: they build a document through aliases before a limit can be
  put on it, and none writes the bytes the Go host writes.
- `saphyr-parser`: the same parser under a younger API (0.x, fewer users).

The SSH configurations of `crates/hostd` (FUG-671) also use the workspace's `base64` (keys and hashed names
in `known_hosts`), `zeroize` (key files, passphrases, passwords) and `rustix` `fs` (the opens that follow no
link out of `~/.ssh` and never block); `client/guard.rs` also writes to the socket through it. Pending
`gate-change-approved` for these uses.

`crates/workitems` (FUG-628) declares no crate of its own: it uses the workspace's `base64` (the list
cursor), `regex` (keys in text), `serde`, `serde_json`, `unicode-general-category` (the initials of a
workspace name), `zeroize`, and `tokio` in tests. Pending `gate-change-approved` for these uses. The reader
of the `.git` files moved to `crates/workspace` (FUG-621), which opens them with the `rustix` it already has
and adds `regex` `unicode-gencat` for the format characters of a branch name. Not taken:

- `gix` and `git2` for the branch name: it is two small files.
- `url` for browse addresses: `fugue-urlpolicy` already reads them as the Go host does.

`crates/vendor-contract` (FUG-621) uses the workspace's `rustix` (`fs`): the home of an extra account is made, checked and
closed to other users through directory handles that follow no link. Pending `gate-change-approved` for this use.

Not taken for `crates/urlpolicy` and `crates/transcript` (FUG-619), which declare no crate of their own
beyond `regex`, the workspace's `tokio`, `tokio-util` and, in tests, `serde` and `serde_json`:

- `url`, `fluent-uri` and `iri-string` for the URL policy. Each reads by its own standard, and the
  policy must never accept an address the Go host refuses: the WHATWG reading in `url` rewrites
  backslashes, tabs and numeric hosts into accepted forms.
- `serde_json` for reading tool output in `crates/transcript`. It refuses a lone surrogate that the Go
  host accepts, stops at 128 levels and does not report the order and text the way the details need.
