export type PreviewKind =
  | "showcase"
  | "session-preview"
  | "app-frame"
  | "app-host"
  | "inbox-preview"
  | "vault-preview"
  | "workspace-preview"
  | "accounts-preview"
  | "failure-preview"
  | "team-preview"
  | "workitems-preview"
  | "memory-preview"
  | "ssh-preview"
  | "database-preview"
  | "api-preview";

const PREVIEW_PARAMS: readonly PreviewKind[] = [
  "showcase",
  "session-preview",
  "app-frame",
  "app-host",
  "inbox-preview",
  "vault-preview",
  "workspace-preview",
  "accounts-preview",
  "failure-preview",
  "team-preview",
  "workitems-preview",
  "memory-preview",
  "ssh-preview",
  "database-preview",
  "api-preview",
];

/**
 * Selects a preview scene only outside the production `app://` protocol.
 * Production Electron serves the renderer from `app://app/`; Vite dev and
 * Playwright's `rendererServer` serve over `http://`.
 */
export function selectPreview(location: Pick<Location, "protocol" | "search">): PreviewKind | null {
  if (location.protocol === "app:") return null;
  const params = new URLSearchParams(location.search);
  for (const kind of PREVIEW_PARAMS) {
    if (params.has(kind)) return kind;
  }
  return null;
}
