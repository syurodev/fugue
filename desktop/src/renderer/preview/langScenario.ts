// `?session-preview=go-to-definition` (FUG-268): the file editor's session with a host that answers the language server
// service like the real one (file editor §5.3): consent first, then definitions of a handful of names of guard.go, one
// inside the root, one in the standard library outside it, and two for `guard`. The page exposes `window.__lang` so a test
// plays the machine: it installs or removes gopls and reads what the app asked.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import {
  GoToDefinitionResponseSchema,
  ListLanguageServersResponseSchema,
  SetLanguageConsentResponseSchema,
  SyncDocumentResponseSchema,
} from "../../gen/fugue/lang/v1/lang_pb";
import { ReadLocalFileResponseSchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { fileEditorScenario } from "./fileEditorScenario";
import type { PreviewHost, PreviewScenario } from "./previewHost";

const GUARD = "internal/git/guard.go";
const MAIN = "cmd/fugue/main.go";
const ROOT = "desktop";
const STDLIB = "/usr/local/go/src/strings/strings.go";
const STDLIB_TEXT = [
  "// Package strings implements simple functions to manipulate UTF-8 encoded strings.",
  "package strings",
  "",
  "// Contains reports whether substr is within s.",
  "func Contains(s, substr string) bool {",
  "\treturn Index(s, substr) >= 0",
  "}",
].join("\n");

/** What the page's test reads and sets: the machine's side of the language servers. */
export interface LangMachine {
  /** Whether `gopls` is installed. */
  gopls: boolean;
  /** The consent the workspace holds. */
  consent(): "ask" | "allow" | "deny";
  /** Every GoToDefinition the app asked: file, zero-based line and character. */
  readonly asks: { readonly path: string; readonly line: number; readonly character: number }[];
  /** Every SyncDocument the app sent: file, version, whether it closed the document, and the text length. */
  readonly syncs: { readonly path: string; readonly version: number; readonly closed: boolean; readonly length: number }[];
}

declare global {
  interface Window {
    __lang?: LangMachine;
  }
}

const refusal = (code: Code, publicCode: string) => new ConnectError("refused", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);

let bind: (() => void) | null = null;

/** Gives the page's test its `window.__lang`. */
export function attachLang(_host: PreviewHost): void {
  bind?.();
}

/** The definitions the scenario knows, by file and position: the name under the position is one of four. */
function answer(path: string, line: number, character: number) {
  if (path !== GUARD) return [];
  const within = (from: number, length: number) => character >= from && character <= from + length;
  if (line === 10 && within(9, "ErrOutside".length))
    return [{ insideRoot: true, rootName: ROOT, path: GUARD, absolutePath: `/home/dev/fugue/desktop/${GUARD}`, line: 5, character: 4 }];
  if (line === 9 && within(12, "Contains".length)) return [{ insideRoot: false, rootName: "", path: "", absolutePath: STDLIB, line: 4, character: 5 }];
  if (line === 8 && within(5, "guard".length)) {
    return [
      { insideRoot: true, rootName: ROOT, path: GUARD, absolutePath: `/home/dev/fugue/desktop/${GUARD}`, line: 8, character: 5 },
      { insideRoot: true, rootName: ROOT, path: MAIN, absolutePath: `/home/dev/fugue/desktop/${MAIN}`, line: 2, character: 5 },
    ];
  }
  return [];
}

export function langScenario(): PreviewScenario {
  const base = fileEditorScenario();
  let consent: "ask" | "allow" | "deny" = "ask";
  const machine: LangMachine = { gopls: true, consent: () => consent, asks: [], syncs: [] };
  bind = () => {
    window.__lang = machine;
  };
  const original = base.workspace?.readLocalFile;
  return {
    ...base,
    workspace: {
      ...base.workspace,
      readLocalFile: (req, ctx) => {
        if (req.path !== STDLIB) return original ? (original(req, ctx) as never) : (undefined as never);
        return create(ReadLocalFileResponseSchema, {
          kind: "text",
          content: `${STDLIB_TEXT}\n`,
          totalLines: BigInt(STDLIB_TEXT.split("\n").length + 1),
          language: "go",
          sizeBytes: BigInt(STDLIB_TEXT.length + 1),
          resolvedPath: STDLIB,
          rootRelativePath: "",
        });
      },
    },
    lang: {
      listLanguageServers: () =>
        create(ListLanguageServersResponseSchema, {
          servers: [
            { language: "go", server: "gopls", installed: machine.gopls, state: consent === "allow" && machine.gopls ? "ready" : "stopped", consent },
            { language: "typescript", server: "typescript-language-server", installed: false, state: "stopped", consent },
            { language: "python", server: "pyright-langserver", installed: false, state: "stopped", consent },
            { language: "rust", server: "rust-analyzer", installed: false, state: "stopped", consent },
          ],
        }),
      setLanguageConsent: (req) => {
        consent = req.allowed ? "allow" : "deny";
        return create(SetLanguageConsentResponseSchema, {});
      },
      syncDocument: (req) => {
        machine.syncs.push({ path: req.path, version: Number(req.version), closed: req.closed, length: req.content.length });
        return create(SyncDocumentResponseSchema, {});
      },
      goToDefinition: (req) => {
        machine.asks.push({ path: req.path, line: req.line, character: req.character });
        if (!machine.gopls) throw refusal(Code.NotFound, "lang.no_server");
        if (consent !== "allow") throw refusal(Code.FailedPrecondition, "lang.consent_required");
        return create(GoToDefinitionResponseSchema, { locations: answer(req.path, req.line, req.character) });
      },
    },
  };
}
