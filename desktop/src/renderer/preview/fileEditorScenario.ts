// `?session-preview=file-editor` (FUG-265): the file-refs session with a host whose disk can be written to and changed
// from outside, like the real one (file editor §5). The page exposes `window.__fileDisk` so a test plays the agent:
// it writes, touches or deletes a file and the host answers with the same `file_changed` event it would publish. The
// host also keeps what the editor sent (saves, the open-file list) for the test to read.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import {
  ReadTurnBaselineResponseSchema,
  ReadWorkspaceFileResponseSchema,
  SetOpenFilesResponseSchema,
  WriteWorkspaceFileResponseSchema,
} from "../../gen/fugue/workspace/v1/workspace_pb";
import { fileRefsScenario } from "./fileRefsScenario";
import type { PreviewHost, PreviewScenario } from "./previewHost";

const WORKSPACE = "ws1";
const ROOT = "desktop";

interface DiskFile {
  /** What the buffer holds: LF line endings, no BOM, no final newline. */
  content: string;
  version: string;
  mtimeNs: number;
  language: string;
  lineEnding: "lf" | "crlf" | "mixed";
  bom: boolean;
  finalNewline: boolean;
  readOnlyReason: string;
}

/** What the host holds of a file from the start of the agent turn that last changed it (FUG-266). */
export type PreviewBaseline = { readonly content: string; readonly turnId?: string; readonly existed?: boolean } | "too_large";

export interface FileDisk {
  /** The agent writes the file: new content, new version, and the host's event. */
  agentWrites(path: string, content: string): void;
  /** Only the stamp moves (touch): same bytes, same version. */
  touch(path: string): void;
  /** The file is deleted. */
  remove(path: string): void;
  /** What the disk holds now. */
  read(path: string): string | undefined;
  /** Every save the host accepted: the version it was based on and the text it was sent. */
  readonly writes: { readonly path: string; readonly base: string; readonly content: string }[];
  /** The files the window said it has open, as the host last heard. */
  openFiles(): readonly string[];
  /** The ReadWorkspaceFile calls the host answered. */
  readonly reads: () => number;
  /** The host keeps (or, with null, drops) the start-of-turn copy of a file: what ReadTurnBaseline answers. */
  setBaseline(path: string, baseline: PreviewBaseline | null): void;
  /** The ReadTurnBaseline calls the host answered: the session and the path asked about. */
  readonly baselineAsks: { readonly sessionId: string; readonly path: string }[];
}

declare global {
  interface Window {
    __fileDisk?: FileDisk;
  }
}

const GUARD = [
  "package git",
  "",
  'import "strings"',
  "",
  "// ErrOutside is returned when a path climbs out of the workspace root.",
  'var ErrOutside = errors.New("path outside the workspace root")',
  "",
  "// guard rejects any path that climbs out of the root.",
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

const refusal = (code: Code, publicCode: string, currentVersion = "") =>
  new ConnectError("refused", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode, currentVersion } }]);

let bindDisk: ((host: PreviewHost) => void) | null = null;

/** Connects the scenario's disk to the page's host: its events go out through it, and the test gets `window.__fileDisk`. */
export function attachFileDisk(host: PreviewHost): void {
  bindDisk?.(host);
}

export function fileEditorScenario(): PreviewScenario {
  const base = fileRefsScenario();
  let versionSeq = 1;
  let mtimeSeq = 1;
  let reads = 0;
  let opened: string[] = [];
  let emit: PreviewHost["emit"] | null = null;
  const disk = new Map<string, DiskFile>();
  const file = (content: string, language: string, extra: Partial<DiskFile> = {}): DiskFile => ({
    content,
    version: `v${versionSeq++}`,
    mtimeNs: mtimeSeq++,
    language,
    lineEnding: "lf",
    bom: false,
    finalNewline: true,
    readOnlyReason: "",
    ...extra,
  });
  disk.set("internal/git/guard.go", file(GUARD, "go"));
  disk.set("cmd/fugue/main.go", file('package main\n\nfunc main() {\n\tprintln("fugue")\n}', "go", { lineEnding: "crlf", bom: true }));
  // A file in a root registered read-only: it opens for reading, and Edit is refused with the reason.
  disk.set("docs/notes.md", file("# Notes\n\nThe guard rejects `..` segments before any read.", "markdown", { readOnlyReason: "root_read_only" }));
  const writes: { path: string; base: string; content: string }[] = [];
  const baselines = new Map<string, PreviewBaseline>();
  const baselineAsks: { sessionId: string; path: string }[] = [];

  const change = (path: string, entry: DiskFile | undefined) =>
    emit?.("workspace_files", "file_changed", {
      workspace_id: WORKSPACE,
      root_name: ROOT,
      path,
      ...(entry ? { version: entry.version, size: entry.content.length, mtime_ns: entry.mtimeNs } : { deleted: true }),
    });

  const api: FileDisk = {
    agentWrites(path, content) {
      const entry = disk.get(path);
      if (!entry) return;
      entry.content = content;
      entry.version = `v${versionSeq++}`;
      entry.mtimeNs = mtimeSeq++;
      change(path, entry);
    },
    touch(path) {
      const entry = disk.get(path);
      if (!entry) return;
      entry.mtimeNs = mtimeSeq++;
      change(path, entry);
    },
    remove(path) {
      disk.delete(path);
      change(path, undefined);
    },
    read: (path) => disk.get(path)?.content,
    writes,
    openFiles: () => opened,
    reads: () => reads,
    setBaseline(path, baseline) {
      if (baseline === null) baselines.delete(path);
      else baselines.set(path, baseline);
    },
    baselineAsks,
  };
  bindDisk = (host) => {
    emit = host.emit.bind(host);
    window.__fileDisk = api;
  };

  const original = base.workspace?.readLocalFile;
  return {
    ...base,
    // The turn is over, so File | Diff shows its plain baseline; a test starts a turn with `host.setSessionState` (FUG-272).
    sessions: base.sessions.map((s) => ({ ...s, state: "ready" })),
    workspace: {
      ...base.workspace,
      readLocalFile: (req, ctx) => {
        const entry = disk.get(req.path);
        if (!entry) return original ? (original(req, ctx) as never) : (undefined as never);
        const content = entry.finalNewline ? `${entry.content}\n` : entry.content;
        return {
          kind: "text",
          content,
          totalLines: BigInt(content.split("\n").length),
          language: entry.language,
          truncated: false,
          sizeBytes: BigInt(content.length),
          resolvedPath: `/home/dev/fugue/desktop/${req.path}`,
          rootRelativePath: req.path,
        } as never;
      },
      readWorkspaceFile: (req) => {
        reads++;
        const entry = disk.get(req.path);
        if (!entry) throw refusal(Code.NotFound, "workspace.file_not_found");
        return create(ReadWorkspaceFileResponseSchema, {
          content: entry.content,
          totalLines: BigInt(entry.content.split("\n").length),
          language: entry.language,
          version: entry.version,
          lineEnding: entry.lineEnding,
          bom: entry.bom,
          finalNewline: entry.finalNewline,
          readOnly: entry.readOnlyReason !== "",
          readOnlyReason: entry.readOnlyReason,
          size: BigInt(entry.content.length),
          mtimeNs: BigInt(entry.mtimeNs),
        });
      },
      writeWorkspaceFile: (req) => {
        const entry = disk.get(req.path);
        if (!entry) throw refusal(Code.NotFound, "workspace.file_not_found");
        if (entry.version !== req.baseVersion) throw refusal(Code.Aborted, "workspace.file_changed", entry.version);
        writes.push({ path: req.path, base: req.baseVersion, content: req.content });
        entry.content = req.content;
        entry.version = `v${versionSeq++}`;
        entry.mtimeNs = mtimeSeq++;
        // The host publishes its own write too, before the answer is read: the editor must not treat it as news.
        change(req.path, entry);
        return create(WriteWorkspaceFileResponseSchema, { version: entry.version, size: BigInt(entry.content.length), mtimeNs: BigInt(entry.mtimeNs) });
      },
      readTurnBaseline: (req) => {
        baselineAsks.push({ sessionId: req.sessionId, path: req.path });
        const held = baselines.get(req.path);
        if (held === undefined) return create(ReadTurnBaselineResponseSchema, { status: "none" });
        if (held === "too_large") return create(ReadTurnBaselineResponseSchema, { status: "too_large", turnId: "turn-1", fileExisted: true });
        return create(ReadTurnBaselineResponseSchema, {
          status: "available",
          turnId: held.turnId ?? "turn-1",
          content: held.content,
          fileExisted: held.existed ?? true,
        });
      },
      setOpenFiles: (req) => {
        opened = req.files.map((f) => f.path);
        return create(SetOpenFilesResponseSchema, { watched: opened.length });
      },
    },
  };
}
