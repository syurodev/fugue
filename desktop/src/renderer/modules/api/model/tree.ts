// The collection tree of the API module (FUG-351, api-client.mdx §4.1 and §10): folders and requests as rows, the search over them, and
// the paths a new, copied, renamed or moved request gets. Pure: the sidebar owns the data and the open state.

import { API_REQUEST_SUFFIX, API_ROOT_DIR, type ApiCollectionVM, type ApiRequestSummaryVM } from "../../../data";

export const ROOT_FOLDER = API_ROOT_DIR;
/** The folder the environments live in; no request is ever listed under it. */
const ENVIRONMENTS_FOLDER = `${API_ROOT_DIR}/environments`;
export const DEFAULT_REQUEST_NAME = "New request";

export interface FolderRow {
  readonly kind: "folder";
  readonly key: string;
  readonly path: string;
  readonly name: string;
  readonly depth: number;
  readonly expanded: boolean;
}

export interface RequestRow {
  readonly kind: "request";
  readonly key: string;
  readonly path: string;
  readonly name: string;
  readonly method: string;
  readonly depth: number;
  readonly request: ApiRequestSummaryVM;
}

export type ApiTreeRow = FolderRow | RequestRow;

const folderKey = (path: string) => `folder:${path}`;
const requestKey = (path: string) => `request:${path}`;

/** The folder a path is in; the root for a file at the top. */
export function parentFolder(path: string): string {
  const at = path.lastIndexOf("/");
  return at <= ROOT_FOLDER.length ? ROOT_FOLDER : path.slice(0, at);
}

const lastSegment = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const depthOf = (folder: string) => (folder === ROOT_FOLDER ? 0 : folder.slice(ROOT_FOLDER.length + 1).split("/").length);

/** Every folder of the collection: the ones the host lists, the ones the requests sit in, and the ones the user made and has not filled yet. */
export function folderPaths(collection: ApiCollectionVM, draftFolders: ReadonlySet<string>): readonly string[] {
  const all = new Set<string>();
  const add = (folder: string) => {
    for (let at = folder; at.length > ROOT_FOLDER.length && !all.has(at); at = parentFolder(at)) all.add(at);
  };
  for (const f of collection.folders) add(parentFolderOfFile(f.path));
  for (const r of collection.requests) add(parentFolder(r.path));
  for (const d of draftFolders) add(d);
  return [...all].filter((f) => f !== ENVIRONMENTS_FOLDER && !f.startsWith(`${ENVIRONMENTS_FOLDER}/`)).sort((a, b) => a.localeCompare(b));
}

/** A `collection.yaml` record's path names the file; the folder is its directory. */
function parentFolderOfFile(path: string): string {
  return path.endsWith("/collection.yaml") ? path.slice(0, path.length - "/collection.yaml".length) : path;
}

const byName = (a: { readonly name: string }, b: { readonly name: string }) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" });

/**
 * What a request matches on: name, file path, method and the URL text stored in its file. The listing carries no URL, so `url` is what
 * a search read with GetRequest (undefined until it is read); it is matched as written, `{{name}}` included, never resolved.
 */
export function matchesQuery(request: ApiRequestSummaryVM, query: string, url?: string): boolean {
  const needle = query.trim().toLowerCase();
  if (needle === "") return true;
  const relative = request.path.slice(ROOT_FOLDER.length + 1).toLowerCase();
  return (
    request.name.toLowerCase().includes(needle) ||
    relative.includes(needle) ||
    request.method.toLowerCase().includes(needle) ||
    (url?.toLowerCase().includes(needle) ?? false)
  );
}

export interface BuildInput {
  readonly collection: ApiCollectionVM;
  readonly expanded: ReadonlySet<string>;
  readonly query: string;
  readonly draftFolders: ReadonlySet<string>;
  /** The URL text read so far for each request path, for the search. */
  readonly urls?: ReadonlyMap<string, string>;
}

/** The visible rows, folders before requests, each sorted by name. A search lists the matches under their folders, all open. */
export function buildRows({ collection, expanded, query, draftFolders, urls }: BuildInput): readonly ApiTreeRow[] {
  const searching = query.trim() !== "";
  const requests = collection.requests.filter((r) => !r.path.startsWith(`${ENVIRONMENTS_FOLDER}/`) && matchesQuery(r, query, urls?.get(r.path)));
  const folders = folderPaths(collection, draftFolders);
  const requestsIn = new Map<string, ApiRequestSummaryVM[]>();
  for (const r of requests) requestsIn.set(parentFolder(r.path), [...(requestsIn.get(parentFolder(r.path)) ?? []), r]);
  const countUnder = (folder: string) => requests.filter((r) => r.path.startsWith(`${folder}/`)).length;
  // While searching, a folder with no match under it is hidden; a folder the user made and has not filled yet stays out of a search too.
  const shown = (folder: string) => !searching || countUnder(folder) > 0;
  const childFolders = (parent: string) =>
    folders
      .filter((f) => parentFolder(f) === parent && shown(f))
      .map((path) => ({ path, name: lastSegment(path) }))
      .sort(byName);

  const rows: ApiTreeRow[] = [];
  const walk = (folder: string): void => {
    for (const child of childFolders(folder)) {
      const open = searching || expanded.has(child.path);
      rows.push({
        kind: "folder",
        key: folderKey(child.path),
        path: child.path,
        name: child.name,
        depth: depthOf(child.path) - 1,
        expanded: open,
      });
      if (open) walk(child.path);
    }
    for (const r of [...(requestsIn.get(folder) ?? [])].sort(byName)) {
      rows.push({ kind: "request", key: requestKey(r.path), path: r.path, name: r.name, method: r.method, depth: depthOf(folder), request: r });
    }
  };
  walk(ROOT_FOLDER);
  return rows;
}

/** A file name for a request's name: lower-case words joined with `-`, never empty. */
export function slugOf(name: string): string {
  const slug = name
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/đ/g, "d")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60)
    .replace(/-+$/g, "");
  return slug === "" ? "request" : slug;
}

/** The first free `<folder>/<slug>.request.yaml`, then `<slug>-2` and so on. `self` is the file a rename starts from, which never blocks itself. */
export function uniqueRequestPath(folder: string, name: string, taken: ReadonlySet<string>, self?: string): string {
  const slug = slugOf(name);
  for (let n = 1; ; n++) {
    const path = `${folder}/${n === 1 ? slug : `${slug}-${n}`}${API_REQUEST_SUFFIX}`;
    if (!taken.has(path) || path === self) return path;
  }
}

/** The name of a copy: "Get user" becomes "Get user copy", and a copy of a copy "Get user copy 2". */
export function copyName(name: string, existing: ReadonlySet<string>): string {
  const base = name.replace(/ copy( \d+)?$/, "");
  let candidate = `${base} copy`;
  for (let n = 2; existing.has(candidate); n++) candidate = `${base} copy ${n}`;
  return candidate;
}

/** A folder name is one path segment the host's file layer accepts. */
export function folderNameError(name: string, siblings: ReadonlySet<string>): string | undefined {
  const trimmed = name.trim();
  if (trimmed === "") return "Enter a folder name.";
  if (/[/\\]/.test(trimmed) || trimmed === "." || trimmed === ".." || trimmed.startsWith(".")) return "Use a plain name, without slashes or a leading dot.";
  if (/\p{Cc}/u.test(trimmed)) return "Use letters, digits and punctuation only.";
  if (trimmed.toLowerCase() === "environments") return "That name is reserved for environments.";
  if (siblings.has(trimmed.toLowerCase())) return "A folder with this name already exists here.";
  return undefined;
}

export function requestNameError(name: string): string | undefined {
  if (name.trim() === "") return "Enter a request name.";
  if (/\p{Cc}/u.test(name)) return "Use letters, digits and punctuation only.";
  return undefined;
}

/** The label of a folder in a picker: its path inside the collection, `/` for the top. */
export function folderLabel(folder: string): string {
  return folder === ROOT_FOLDER ? "/" : `/${folder.slice(ROOT_FOLDER.length + 1)}`;
}

/** What each method's chip looks like: a hue of the kit's palette, one per verb that has its own habit. */
export type MethodHue = "green" | "blue" | "orange" | "red" | "violet" | "teal";

const METHOD_HUES: Readonly<Record<string, MethodHue>> = {
  GET: "green",
  POST: "blue",
  PUT: "orange",
  PATCH: "violet",
  DELETE: "red",
};

export function methodHue(method: string): MethodHue {
  return METHOD_HUES[method] ?? "teal";
}

/** The chip's text: HEAD, OPTIONS and DELETE would not fit a fixed width, so they are cut to four letters. */
export function methodChip(method: string): string {
  if (method === "") return "—";
  const short: Record<string, string> = { DELETE: "DEL", OPTIONS: "OPT", PATCH: "PTCH" };
  return short[method] ?? method.slice(0, 4);
}
