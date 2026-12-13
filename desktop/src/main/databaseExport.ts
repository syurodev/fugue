// The database export's save dialog (FUG-306). The main process owns the dialog and the grant:
//
//  - Only the trusted app frame of a managed window may ask, and only with a session, a workspace and a format from a fixed set.
//  - The dialog's default name is built here from the format. The renderer names no file, directory or title.
//  - The chosen path goes to the host's grant through the hostlink and never back to the page: the answer holds a token and the file's
//    base name for display.
//  - One dialog at a time per window, so a page cannot stack dialogs.
import path from "node:path";
import { EXPORT_FORMAT_INFO, type ExportChooseResult, type ExportFormat, parseExportChooseRequest } from "../shared/databaseExport";
import type { IpcInvokeEventLike } from "./windowManager";

export interface GrantAnswer {
  readonly ok: boolean;
  readonly token?: string;
  readonly expiresAtMs?: number;
  readonly exists?: boolean;
  readonly code?: string;
}

export interface DatabaseExportDeps {
  trustedWindow(event: IpcInvokeEventLike): { readonly id: number } | null;
  /** Opens the save dialog over the window; resolves with the chosen path, null on cancel. */
  chooseSavePath(windowId: number, defaultName: string, filter: { readonly name: string; readonly extension: string }): Promise<string | null>;
  /** Registers the path with the host through the hostlink (the renderer has no such call). */
  registerGrant(request: { windowId: number; sessionId: string; workspaceId: string; path: string }): Promise<GrantAnswer>;
}

export const DEFAULT_EXPORT_NAME = "export";

export function defaultExportName(format: ExportFormat): string {
  return `${DEFAULT_EXPORT_NAME}.${EXPORT_FORMAT_INFO[format].extension}`;
}

export function createDatabaseExportHandler(deps: DatabaseExportDeps): (event: IpcInvokeEventLike, raw: unknown) => Promise<ExportChooseResult> {
  const open = new Set<number>();
  return async (event, raw) => {
    const win = deps.trustedWindow(event);
    const request = parseExportChooseRequest(raw);
    if (!win || !request || open.has(win.id)) return { status: "refused" };
    open.add(win.id);
    try {
      const info = EXPORT_FORMAT_INFO[request.format];
      const chosen = await deps.chooseSavePath(win.id, defaultExportName(request.format), { name: info.label, extension: info.extension });
      if (chosen === null || chosen === "") return { status: "canceled" };
      const answer = await deps.registerGrant({ windowId: win.id, sessionId: request.sessionId, workspaceId: request.workspaceId, path: chosen });
      if (!answer.ok || !answer.token || typeof answer.expiresAtMs !== "number") return { status: "failed", code: answer.code ?? "unavailable" };
      return { status: "chosen", token: answer.token, fileName: path.basename(chosen), exists: answer.exists === true, expiresAtMs: answer.expiresAtMs };
    } finally {
      open.delete(win.id);
    }
  };
}
