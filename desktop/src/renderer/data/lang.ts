// The language server side of the Host API (FUG-268, file editor §5.3): go to definition through the servers installed on
// the machine. A failure is a typed reason; file text and paths never go into an error message. The host decides what a
// location may be: the app only opens what it returns.

import type { Client } from "@connectrpc/connect";
import type { LangService } from "../../gen/fugue/lang/v1/lang_pb";
import { publicCodeOf } from "../rpc/errorDetails";

export type LangClient = Client<typeof LangService>;

export type LangFailure = "consent_required" | "no_server" | "timeout" | "server_failed" | "failed";

export class LangError extends Error {
  constructor(readonly reason: LangFailure) {
    super(`language server request not handled: ${reason}`);
    this.name = "LangError";
  }
}

const FAILURES: Readonly<Record<string, LangFailure>> = {
  "lang.consent_required": "consent_required",
  "lang.no_server": "no_server",
  "lang.timeout": "timeout",
  "lang.server_failed": "server_failed",
};

function failureOf(error: unknown): LangError {
  if (error instanceof LangError) return error;
  const code = publicCodeOf(error);
  return new LangError((code && FAILURES[code]) || "failed");
}

export type ServerState = "stopped" | "starting" | "ready" | "failed";
export type Consent = "ask" | "allow" | "deny";

/** One known language, as ListLanguageServers reports it. */
export interface LanguageServerVM {
  /** The server's language group: go, typescript (also JavaScript), python, rust or c. */
  readonly language: string;
  /** The command to look up in PATH. */
  readonly server: string;
  readonly installed: boolean;
  readonly state: ServerState;
  readonly consent: Consent;
}

/** A definition the host accepted. Lines and characters are zero-based; a character counts UTF-16 code units. */
export interface DefinitionLocation {
  /** A file in a registered root (`rootName` and `path` name it); otherwise `absolutePath` names a file to open read-only. */
  readonly insideRoot: boolean;
  readonly rootName: string;
  readonly path: string;
  readonly absolutePath: string;
  readonly line: number;
  readonly character: number;
}

export interface DefinitionRequest {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly path: string;
  readonly line: number;
  readonly character: number;
}

export interface SyncRequest {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly path: string;
  readonly version: number;
  readonly content: string;
  readonly closed: boolean;
}

export interface LangActions {
  list(workspaceId: string): Promise<readonly LanguageServerVM[]>;
  setConsent(workspaceId: string, allowed: boolean): Promise<void>;
  sync(request: SyncRequest): Promise<void>;
  definition(request: DefinitionRequest): Promise<readonly DefinitionLocation[]>;
}

const STATES: ReadonlySet<string> = new Set<ServerState>(["stopped", "starting", "ready", "failed"]);
const CONSENTS: ReadonlySet<string> = new Set<Consent>(["ask", "allow", "deny"]);

export function createLangActions(client: LangClient, newCommandId: () => string = () => crypto.randomUUID()): LangActions {
  return {
    async list(workspaceId) {
      try {
        const res = await client.listLanguageServers({ workspaceId });
        return res.servers.map((s) => ({
          language: s.language,
          server: s.server,
          installed: s.installed,
          state: STATES.has(s.state) ? (s.state as ServerState) : "stopped",
          consent: CONSENTS.has(s.consent) ? (s.consent as Consent) : "ask",
        }));
      } catch (error) {
        throw failureOf(error);
      }
    },
    async setConsent(workspaceId, allowed) {
      try {
        await client.setLanguageConsent({ commandId: newCommandId(), workspaceId, allowed });
      } catch (error) {
        throw failureOf(error);
      }
    },
    async sync(request) {
      try {
        await client.syncDocument({ ...request, version: BigInt(request.version) });
      } catch (error) {
        throw failureOf(error);
      }
    },
    async definition(request) {
      try {
        const res = await client.goToDefinition(request);
        return res.locations.map((l) => ({
          insideRoot: l.insideRoot,
          rootName: l.rootName,
          path: l.path,
          absolutePath: l.absolutePath,
          line: l.line,
          character: l.character,
        }));
      } catch (error) {
        throw failureOf(error);
      }
    },
  };
}

/** The language of the server a file name belongs to, for the "No language server for Go" line. */
const LANGUAGE_NAMES: Readonly<Record<string, string>> = {
  go: "Go",
  typescript: "TypeScript and JavaScript",
  python: "Python",
  rust: "Rust",
  c: "C and C++",
};

export function languageName(language: string): string {
  return LANGUAGE_NAMES[language] ?? language;
}

/** The server row that serves a file, by its extension; undefined when the table has none. */
export function serverForFile(servers: readonly LanguageServerVM[], fileName: string): LanguageServerVM | undefined {
  const ext = fileName.slice(fileName.lastIndexOf(".")).toLowerCase();
  const language = EXTENSION_LANGUAGE[ext];
  return language === undefined ? undefined : servers.find((s) => s.language === language);
}

const EXTENSION_LANGUAGE: Readonly<Record<string, string>> = {
  ".go": "go",
  ".ts": "typescript",
  ".tsx": "typescript",
  ".mts": "typescript",
  ".cts": "typescript",
  ".js": "typescript",
  ".jsx": "typescript",
  ".mjs": "typescript",
  ".cjs": "typescript",
  ".py": "python",
  ".pyi": "python",
  ".rs": "rust",
  ".c": "c",
  ".h": "c",
  ".cc": "c",
  ".cpp": "c",
  ".cxx": "c",
  ".hpp": "c",
  ".hh": "c",
};
