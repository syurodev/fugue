// "New .sql file" (FUG-293): the name of a query file, and where it goes. The connection's name is the user's text, so it is made safe as a file
// name first: no folder separator, no control character, no name the platform reserves.

/** The longest stem of a generated name, before `-<n>.sql`. */
export const STEM_MAX = 48;

const RESERVED = /^(con|prn|aux|nul|com[0-9]|lpt[0-9])$/i;

/** A connection's name as the first part of a file name; never empty, never a path, never a name Windows reserves. */
export function fileStem(connectionName: string): string {
  const cleaned = connectionName
    .normalize("NFKC")
    // Everything outside letters, numbers, dot, dash and underscore becomes a dash (this also removes separators, controls and bidi characters).
    .replace(/[^\p{L}\p{N}._-]+/gu, "-")
    .replace(/\.{2,}/g, ".")
    .replace(/-{2,}/g, "-")
    .replace(/^[-._]+|[-._]+$/g, "")
    .slice(0, STEM_MAX)
    .replace(/[-._]+$/g, "");
  if (cleaned === "") return "query";
  return RESERVED.test(cleaned) ? `db-${cleaned}` : cleaned;
}

/** `queries/orders-3.sql`: the folder is root-relative, "" for the root itself. */
export function queryPath(folder: string, stem: string, n: number): string {
  const dir = folder.replace(/^\/+|\/+$/g, "");
  return `${dir === "" ? "" : `${dir}/`}${stem}-${n}.sql`;
}

/** The workspace folder of new query files. */
export const DEFAULT_QUERY_FOLDER = "queries";

/** The most numbers tried before giving up: a folder with this many `<name>-<n>.sql` files is not one the user meant. */
export const MAX_NEW_FILE_TRIES = 200;

export interface RootRef {
  readonly name: string;
  readonly path: string;
  readonly writable: boolean;
}

/**
 * The root and the root-relative folder an absolute folder the user picked is in, or null when it is in no writable root. A root holds a folder only
 * at a path boundary (`/work/app` does not hold `/work/app-old`), and a folder with `..` in it is refused rather than normalised.
 */
export function locateFolder(roots: readonly RootRef[], picked: string): { readonly rootName: string; readonly folder: string } | null {
  const clean = picked.replace(/[\\/]+$/, "");
  if (clean === "" || clean.split(/[\\/]/).includes("..")) return null;
  for (const root of roots) {
    if (!root.writable) continue;
    const base = root.path.replace(/[\\/]+$/, "");
    if (clean === base) return { rootName: root.name, folder: "" };
    if (clean.startsWith(`${base}/`) || clean.startsWith(`${base}\\`))
      return { rootName: root.name, folder: clean.slice(base.length + 1).replaceAll("\\", "/") };
  }
  return null;
}

export type CreateOutcome =
  | { readonly kind: "created"; readonly path: string }
  | { readonly kind: "failed"; readonly reason: "no_root" | "outside" | "invalid" | "read_only" | "too_many" | "failed" };

/** The part of the host's editor that creates a file. A file that exists makes `create` reject with reason `exists`. */
export type CreateFile = (path: string) => Promise<void>;

/**
 * Creates `<folder>/<stem>-<n>.sql` with the smallest `n` that is free: the host never replaces a file, so a name that is taken is
 * skipped and the next number is tried. Anything else the host refuses ends it.
 */
export async function createQueryFile(
  create: CreateFile,
  where: { readonly folder: string; readonly stem: string },
  isTaken: (error: unknown) => boolean,
  reasonOf: (error: unknown) => "outside" | "invalid" | "read_only" | "failed",
): Promise<CreateOutcome> {
  for (let n = 1; n <= MAX_NEW_FILE_TRIES; n++) {
    const path = queryPath(where.folder, where.stem, n);
    try {
      await create(path);
      return { kind: "created", path };
    } catch (error) {
      if (!isTaken(error)) return { kind: "failed", reason: reasonOf(error) };
    }
  }
  return { kind: "failed", reason: "too_many" };
}

/** What the user is told when no file was made. */
export function newFileFailureText(reason: Extract<CreateOutcome, { kind: "failed" }>["reason"]): string {
  switch (reason) {
    case "no_root":
      return "This workspace has no folder that can be written to, so there is nowhere to make the file.";
    case "outside":
      return "Choose a folder inside one of the workspace's folders.";
    case "invalid":
      return "A query file cannot be made there. Hidden folders and node_modules are not allowed.";
    case "read_only":
      return "That folder cannot be written to.";
    case "too_many":
      return "That folder already holds a long run of files with this name. Choose another folder.";
    case "failed":
      return "The file could not be created. Try again in a moment.";
  }
}
