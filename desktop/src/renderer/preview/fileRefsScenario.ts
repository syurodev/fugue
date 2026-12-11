// `?session-preview=file-refs` (FUG-261): a session whose transcript names files in every place a reference can
// appear (a user's @mention, tool rows, markdown code, a link), beside the File slot it opens. The in-page host
// answers ReadLocalFile for a handful of paths; `docs/gone.md` does not exist, `assets/logo.bin` is binary.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { TranscriptKind as K, type TranscriptEntry } from "../../gen/fugue/transcript/v1/transcript_pb";
import { ReadLocalFileResponseSchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { entry, type PreviewScenario } from "./previewHost";
import { transcriptScenario } from "./scenarios";

const ROOT = "/home/dev/fugue/desktop";
const HOME = "/home/dev";

const GUARD = [
  "package git",
  "",
  'import "strings"',
  "",
  "// ErrOutside is returned when a path climbs out of the workspace root.",
  'var ErrOutside = errors.New("path outside the workspace root")',
  ...Array.from({ length: 34 }, (_, i) => `// rule ${i + 1}: reads stay inside the root`),
  "func guard(path string) error {",
  '\tif strings.Contains(path, "..") {',
  "\t\treturn ErrOutside",
  "\t}",
  "\treturn nil",
  "}",
  "",
  "func clean(path string) string {",
  "\treturn strings.TrimSpace(path)",
  "}",
].join("\n");

const FILES: Readonly<Record<string, { readonly text: string; readonly language: string; readonly outside?: boolean }>> = {
  "internal/git/guard.go": { text: GUARD, language: "go" },
  "cmd/fugue/main.go": { text: 'package main\n\nfunc main() {\n\tprintln("fugue")\n}', language: "go" },
  "docs/notes.md": { text: "# Notes\n\nThe guard rejects `..` segments before any read.\n", language: "markdown" },
  [`${HOME}/.claude/skills/review/SKILL.md`]: {
    text: "---\nname: review\ndescription: Review a change for debt and security\n---\n\nRead the diff first, then the tests.\n",
    language: "markdown",
    outside: true,
  },
};

const BINARY = "assets/logo.bin";

/** The path the host would resolve: relative to the root, `~/` expanded, the root's own absolute prefix dropped. */
function normalize(path: string): string {
  if (path.startsWith("~/")) return `${HOME}/${path.slice(2)}`;
  if (path.startsWith(`${ROOT}/`)) return path.slice(ROOT.length + 1);
  return path.replace(/^\.\//, "");
}

const refusal = (code: Code, publicCode: string) => new ConnectError("refused", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);

const T0 = Date.parse("2026-12-11T09:00:00Z");
const at = (seconds: number) => new Date(T0 + seconds * 1000).toISOString();
const EDIT_DIFF = `--- a/internal/git/guard.go\n+++ b/internal/git/guard.go\n@@ -40,6 +40,7 @@\n func guard(path string) error {\n-\treturn nil\n+\tif strings.Contains(path, "..") {\n+\t\treturn ErrOutside\n+\t}\n+\treturn nil\n }`;

const MARKDOWN = [
  "The check lives in `internal/git/guard.go:41-45`; the entry point is `cmd/fugue/main.go`.",
  "",
  "The review skill (`~/.claude/skills/review/SKILL.md`) asks for a test, and `docs/gone.md:3` was never written.",
  "",
  "The binary `assets/logo.bin` has no preview. The pull request is https://github.com/syurodev/fugue/pull/12.",
].join("\n");

export function fileRefsScenario(): PreviewScenario {
  const base = transcriptScenario();
  const list: TranscriptEntry[] = [];
  let seq = 0;
  const add = (kind: K, fields: Pick<Parameters<typeof entry>[0], "metadata" | "view">) => {
    seq += 1;
    list.push(entry({ itemId: `f${seq}`, turnId: "t1", kind, sequence: BigInt(seq), revision: 1n, createdAt: at(seq), updatedAt: at(seq + 1), ...fields }));
  };
  const tool = (name: string, input: unknown, text: string) => ({
    metadata: { tool: name, status: "succeeded", durationMillis: 90n },
    view: { title: "", input: JSON.stringify(input), text },
  });
  add(K.USER_MESSAGE, { view: { text: "Review @internal/git/guard.go:42 against @~/.claude/skills/review/SKILL.md, and look at @docs/gone.md too." } });
  add(K.TOOL_CALL, tool("Read", { file_path: "internal/git/guard.go", offset: 40, limit: 8 }, "func guard(path string) error {"));
  add(K.TOOL_CALL, tool("Edit", { file_path: "internal/git/guard.go" }, EDIT_DIFF));
  add(K.TOOL_CALL, tool("Write", { file_path: "docs/notes.md" }, ""));
  add(K.TOOL_CALL, tool("Grep", { pattern: "ErrOutside", path: "internal" }, "internal/git/guard.go:43:\t\treturn ErrOutside"));
  add(K.ASSISTANT_MESSAGE, { metadata: { model: "claude-sonnet-4-6" }, view: { text: MARKDOWN } });
  return {
    entries: list,
    openItemIds: [],
    pending: [],
    sessions: base.sessions,
    workspace: {
      readLocalFile: (req) => {
        const path = normalize(req.path);
        if (path === BINARY) {
          return create(ReadLocalFileResponseSchema, { kind: "binary", sizeBytes: 20480n, resolvedPath: `${ROOT}/${BINARY}`, rootRelativePath: BINARY });
        }
        if (path === "internal" || path === "docs") {
          return create(ReadLocalFileResponseSchema, { kind: "directory", resolvedPath: `${ROOT}/${path}`, rootRelativePath: path });
        }
        const file = FILES[path];
        if (!file) throw refusal(Code.NotFound, "workspace.file_not_found");
        const lines = file.text.split("\n");
        const start = Number(req.startLine);
        const end = Number(req.endLine);
        const ranged = start > 0 || end > 0;
        const from = Math.max(start, 1);
        const content = ranged ? lines.slice(from - 1, end > 0 ? end : undefined).join("\n") : file.text;
        return create(ReadLocalFileResponseSchema, {
          kind: "text",
          content,
          totalLines: BigInt(lines.length),
          language: file.language,
          truncated: ranged && content !== file.text,
          sizeBytes: BigInt(file.text.length),
          resolvedPath: file.outside ? path : `${ROOT}/${path}`,
          rootRelativePath: file.outside ? "" : path,
        });
      },
    },
  };
}
