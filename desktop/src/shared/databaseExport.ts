// The database export's save dialog (FUG-306). The renderer asks the main process to show the dialog and gets back a one-time token
// for the file the user chose, and the file's name to display. It never sees the directory and it cannot name a file: the path goes
// from the dialog to the main process to the host's grant, and the renderer sends only the token to ExportResult.

export const DB_EXPORT_CHOOSE_CHANNEL = "fugue:db-export-choose";

export const EXPORT_FORMATS = ["csv", "tsv", "json", "markdown", "sql"] as const;
export type ExportFormat = (typeof EXPORT_FORMATS)[number];

/** What each format is called in the dialog and saved as. The extension is the dialog's default; the user's choice of name stays theirs. */
export const EXPORT_FORMAT_INFO: Readonly<Record<ExportFormat, { readonly label: string; readonly extension: string }>> = {
  csv: { label: "CSV", extension: "csv" },
  tsv: { label: "TSV", extension: "tsv" },
  json: { label: "JSON", extension: "json" },
  markdown: { label: "Markdown", extension: "md" },
  sql: { label: "SQL INSERT", extension: "sql" },
};

/** The host's own limit on an identifier of a session or a workspace is far below this; a longer string is not one. */
export const EXPORT_ID_MAX_CHARS = 128;

export interface ExportChooseRequest {
  readonly sessionId: string;
  readonly workspaceId: string;
  readonly format: ExportFormat;
}

export type ExportChooseResult =
  | { readonly status: "chosen"; readonly token: string; readonly fileName: string; readonly exists: boolean; readonly expiresAtMs: number }
  | { readonly status: "canceled" }
  /** The main process refused the request: an untrusted sender, a malformed request, or a dialog already open. */
  | { readonly status: "refused" }
  /** The host refused the grant; `code` is its public error code. */
  | { readonly status: "failed"; readonly code: string };

export interface DatabaseExportBridge {
  /** Shows the save dialog for `format` and returns the grant of the file the user chose. */
  chooseFile(request: ExportChooseRequest): Promise<ExportChooseResult>;
}

const isId = (value: unknown): value is string => typeof value === "string" && value.length > 0 && value.length <= EXPORT_ID_MAX_CHARS;

export function isExportFormat(value: unknown): value is ExportFormat {
  return typeof value === "string" && (EXPORT_FORMATS as readonly string[]).includes(value);
}

/** The request as the main process takes it: exactly these three fields, nothing else is read. */
export function parseExportChooseRequest(raw: unknown): ExportChooseRequest | null {
  if (typeof raw !== "object" || raw === null) return null;
  const { sessionId, workspaceId, format } = raw as Record<string, unknown>;
  if (!isId(sessionId) || !isId(workspaceId) || !isExportFormat(format)) return null;
  return { sessionId, workspaceId, format };
}

/** The answer as the preload hands it to the page; anything that is not exactly an answer is a refusal. */
export function parseExportChooseResult(raw: unknown): ExportChooseResult {
  if (typeof raw !== "object" || raw === null) return { status: "refused" };
  const r = raw as Record<string, unknown>;
  if (r.status === "canceled") return { status: "canceled" };
  if (r.status === "failed" && typeof r.code === "string") return { status: "failed", code: r.code.slice(0, 64) };
  if (
    r.status === "chosen" &&
    typeof r.token === "string" &&
    r.token !== "" &&
    typeof r.fileName === "string" &&
    typeof r.exists === "boolean" &&
    typeof r.expiresAtMs === "number"
  ) {
    return { status: "chosen", token: r.token, fileName: r.fileName, exists: r.exists, expiresAtMs: r.expiresAtMs };
  }
  return { status: "refused" };
}
