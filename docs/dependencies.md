# Dependencies

Every module that `go.mod` requires directly, and every module that provides a `tool`
directive, has a row here with a reason, a license and an approver. The `ui/` module
(`github.com/syurodev/fugue/ui`, ADR 0002) has its own `go.mod`; its modules have their own
section below, governed the same way. Licenses allowed without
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

## The ui module (`github.com/syurodev/fugue/ui`, enters F10.2a)

Rows for the desktop app's own `go.mod` (ADR 0002 §6); none of them reach the core module.

| Module | License | Reason | Approver | Enters |
| --- | --- | --- | --- | --- |
| `gioui.org` | Unlicense OR MIT | Gio immediate-mode GUI toolkit of the desktop app (DA-01) | user, ADR 0002 | F10.2a |
| `golang.org/x/image` | BSD-3-Clause | `font/sfnt` glyph-index checks of the bundled fonts in tests | user, ADR 0002 | F10.2a |
| `github.com/yuin/goldmark` | MIT | CommonMark parsing of vendor markdown into the immutable model of `ui/internal/markdown` (DA-03) | user, roadmap F10.3a | F10.3a |
| `github.com/alecthomas/chroma/v2` | MIT | Syntax tokenization of fenced code blocks into stable roles in `ui/internal/markdown`; lexer only, never the HTML formatter (DA-03) | user, roadmap F10.3a | F10.3a |
| `github.com/godbus/dbus/v5` | BSD-2-Clause | Read `org.freedesktop.portal.Settings` `color-scheme` for the `System` theme mode (FUG-69); previously indirect | owner, FUG-69 | FUG-69 |

Bundled static assets of `ui/` (DA-04), not Go modules:

| Asset | License | Source | Approver |
| --- | --- | --- | --- |
| `ui/internal/fonts/data/Inter-Variable.ttf` | OFL-1.1 | [rsms/inter v4.1](https://github.com/rsms/inter/releases/tag/v4.1) | user, ADR 0002 |
| `ui/internal/fonts/data/JetBrainsMono-Variable.ttf` | OFL-1.1 | [JetBrains/JetBrainsMono v2.304](https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304) | user, ADR 0002 |
| `ui/internal/kit/icondata/testdata/*.txt` (source), `ui/internal/kit/icondata/icondata.go` (generated) | ISC ([LICENSE-lucide.txt](ui/internal/kit/icondata/LICENSE-lucide.txt), kept beside the code like the fonts' OFL files) | [Lucide](https://lucide.dev) icon path data for the icons the kit packages (ui-kit §10), one file per icon, regenerated into `icondata.go` by the committed generator | user, roadmap F10.8 |
| `ui/internal/kit/icondata/testdata/symbols/` (source), `ui/internal/kit/icondata/fileicons.go` (generated) | MIT ([LICENSE-symbols.txt](ui/internal/kit/icondata/LICENSE-symbols.txt), kept beside the code) | [miguelsolorio/vscode-symbols](https://github.com/miguelsolorio/vscode-symbols) (commit `a405d32cca082d838ad7739b6d0044dea9dbbb79`) — file and folder type icons (ui-kit v0.5) | user, roadmap F10.23 |

The OFL-1.1 license files ship beside the fonts (`Inter-OFL.txt`, `JetBrainsMono-OFL.txt`); OFL-1.1 is
an approved open font license per ADR 0002 and is not on the code-license list above because it
licenses embedded font data, not linked code.

## Desktop (`desktop/package.json`, enters FUG-136)

Rows for the npm packages that `desktop/package.json` lists directly (D-35, desktop-shell ES-06 to ES-08). Every version is exact; `TestDesktopPackageSettingsCloseTheSupplyChain` enforces exact pins, the `trustedDependencies` list (only `electron`) and `minimumReleaseAge` and `linker` in `desktop/bunfig.toml`. Transitive packages are covered by the lockfile and those settings, not by a row. The licenses allowed without asking are the same as for Go modules.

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
| `shiki` | 4.6.0 | MIT | Syntax tokens in a Web Worker only, never on the main thread (DA-03, H-60 ER-13) | owner, D-35 | FUG-143 |
| `streamdown` | 2.8.0 | Apache-2.0 | Block-wise markdown of the transcript; raw HTML off, link and image prefix allowlist (H-60 ER-13) | owner, D-35 | FUG-143 |
| `class-variance-authority` | 0.7.1 | Apache-2.0 | Variant classes of the shadcn registry items in `kit/` (H-60 ER-14) | owner, D-35 | FUG-143 |
| `clsx` | 2.1.1 | MIT | Class joining of the merging `cn` used by shadcn registry items | owner, D-35 | FUG-143 |
| `tailwind-merge` | 3.7.1 | MIT | Class conflict merging of the merging `cn` used by shadcn registry items | owner, D-35 | FUG-143 |
| `@shadcn/react` | 0.3.1 | MIT | Unstyled questionnaire primitive behind `kit/questionnaire.tsx` (H-60 ER-14) | owner, D-35 | FUG-144 |
| `vitest` | 5.1.1 | MIT | Unit and integration tests | owner, D-35 | FUG-136 |
| `@playwright/test` | 1.65.1 | Apache-2.0 | Electron end-to-end tests and light/dark goldens | owner, D-35 | FUG-141 |
| `@biomejs/biome` | 2.6.8 | MIT OR Apache-2.0 | Lint and format, including the restricted-import rules of H-60 §11 | owner, D-35 | FUG-136 |

## Pinned outside `go.mod`

| Tool | License | Pin | Why not a `tool` directive |
| --- | --- | --- | --- |
| `github.com/golangci/golangci-lint/v2` | GPL-3.0 (run as a program, never linked) | `GOLANGCI_LINT_VERSION` in `Taskfile.yml` | Its module graph is large and moves with the Go release; it runs as a program through `go run <module>@<version>`. Running a GPL tool does not make this repository GPL. ADR 0001 names this pin; the license is outside the allowed list, so it needs the user's explicit approval in review of this file. |
