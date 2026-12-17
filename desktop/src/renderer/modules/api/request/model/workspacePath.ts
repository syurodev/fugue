// A file the user chose with the operating system's dialog, as a path inside the workspace root (api-client.mdx §4.2: a multipart part or a
// file body names a file in the workspace). The dialog answers with an absolute path; the request stores the path relative to the root.

/** The path of `absolute` under `root`, or null when it is not inside it (or is the root itself). */
export function relativeToRoot(absolute: string, root: string): string | null {
  const strip = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "");
  const base = strip(root);
  const full = strip(absolute);
  if (base === "" || !full.startsWith(`${base}/`)) return null;
  const rest = full.slice(base.length + 1);
  return rest.split("/").includes("..") ? null : rest;
}
