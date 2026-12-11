// `?app-host=1&scenario=files` (FUG-267): the frame over a workspace whose roots hold a small tree, for the Files rail
// and Quick open. `desktop` is writable and has ignored entries (a `.gitignore`d `node_modules`, `dist` and a log
// file), `reference` is a read-only root. The in-page host answers ListWorkspaceDir, FindWorkspaceFiles and ReadLocalFile.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, type ServiceImpl } from "@connectrpc/connect";
import {
  DirEntrySchema,
  FindWorkspaceFilesResponseSchema,
  GetWorkspaceResponseSchema,
  ListWorkspaceDirResponseSchema,
  ReadLocalFileResponseSchema,
  type WorkspaceService,
} from "../../gen/fugue/workspace/v1/workspace_pb";

interface Entry {
  readonly name: string;
  readonly kind: "file" | "dir";
  readonly ignored?: boolean;
}

const TREE: Readonly<Record<string, Readonly<Record<string, readonly Entry[]>>>> = {
  desktop: {
    "": [
      { name: ".gitignore", kind: "file" },
      { name: "README.md", kind: "file" },
      { name: "dist", kind: "dir", ignored: true },
      { name: "node_modules", kind: "dir", ignored: true },
      { name: "package.json", kind: "file" },
      { name: "src", kind: "dir" },
      { name: "build.log", kind: "file", ignored: true },
    ],
    src: [
      { name: "kit", kind: "dir" },
      { name: "main", kind: "dir" },
      { name: "renderer", kind: "dir" },
      { name: "index.ts", kind: "file" },
    ],
    "src/renderer": [
      { name: "App.tsx", kind: "file" },
      { name: "HostFrame.tsx", kind: "file" },
      { name: "main.tsx", kind: "file" },
    ],
    "src/kit": [{ name: "Button.tsx", kind: "file" }],
    "src/main": [{ name: "appMenu.ts", kind: "file" }],
    dist: [{ name: "index.js", kind: "file", ignored: true }],
    node_modules: [{ name: "react", kind: "dir", ignored: true }],
  },
  reference: {
    "": [
      { name: "design", kind: "dir" },
      { name: "glossary.md", kind: "file" },
    ],
    design: [{ name: "file-editor.mdx", kind: "file" }],
  },
};

const ROOTS = [
  { name: "desktop", path: "/w/desktop", access: "rw" },
  { name: "reference", path: "/w/reference", access: "ro" },
] as const;

/** Every file the host would index (ignored ones are not searched), as `[root, path]`. */
function searchable(): readonly (readonly [string, string])[] {
  const out: [string, string][] = [];
  for (const [root, dirs] of Object.entries(TREE)) {
    for (const [dir, entries] of Object.entries(dirs)) {
      const inIgnored = dir.split("/").some((seg) => seg === "dist" || seg === "node_modules");
      for (const e of entries) if (e.kind === "file" && !e.ignored && !inIgnored) out.push([root, dir === "" ? e.name : `${dir}/${e.name}`]);
    }
  }
  return out;
}

/** A case-insensitive subsequence test, enough for a preview of the host's ranking. */
const subsequence = (path: string, query: string): boolean => {
  let at = 0;
  for (const ch of path.toLowerCase()) if (ch === query[at]) at += 1;
  return at === query.length;
};

export function filesWorkspace(): Partial<ServiceImpl<typeof WorkspaceService>> {
  return {
    getWorkspace: (req) =>
      create(GetWorkspaceResponseSchema, {
        workspace: { id: req.id, name: req.id === "ws1" ? "fugue" : "base-doc", roots: req.id === "ws1" ? [...ROOTS] : [] },
      }),
    listWorkspaceDir: (req) => {
      const entries = TREE[req.rootName]?.[req.path === "." ? "" : req.path];
      if (!entries) throw new ConnectError("no such directory", Code.NotFound);
      return create(ListWorkspaceDirResponseSchema, {
        entries: entries.map((e) => create(DirEntrySchema, { name: e.name, kind: e.kind, size: e.kind === "file" ? 1200n : 0n, ignored: e.ignored ?? false })),
      });
    },
    findWorkspaceFiles: (req) => {
      const query = req.query.toLowerCase().replace(/\s+/g, "");
      const hits = searchable().filter(([, path]) => subsequence(path, query));
      // Names that contain the query first, then the shorter path, as the host ranks.
      hits.sort(
        (a, b) =>
          Number(b[1].toLowerCase().includes(query)) - Number(a[1].toLowerCase().includes(query)) || a[1].length - b[1].length || a[1].localeCompare(b[1]),
      );
      return create(FindWorkspaceFilesResponseSchema, { files: hits.slice(0, req.limit || 50).map(([rootName, path]) => ({ rootName, path })) });
    },
    readLocalFile: (req) => {
      const text = `// ${req.path}\nexport const answer = 42;\n`;
      return create(ReadLocalFileResponseSchema, {
        kind: "text",
        content: text,
        totalLines: 3n,
        language: "typescript",
        sizeBytes: BigInt(text.length),
        resolvedPath: req.path.startsWith("/") ? req.path : `/w/desktop/${req.path}`,
        rootRelativePath: req.path,
      });
    },
  };
}
