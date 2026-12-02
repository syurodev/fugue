// A tool's input arrives as the vendor's JSON text. Only the few fields a row
// shows are read; every value is the vendor's text: displayed, never acted on.

export interface ToolInputFields {
  readonly filePath: string;
  readonly command: string;
  readonly pattern: string;
  readonly directory: string;
  readonly url: string;
  readonly description: string;
  readonly startLine: number;
  readonly endLine: number;
}

const EMPTY: ToolInputFields = { filePath: "", command: "", pattern: "", directory: "", url: "", description: "", startLine: 0, endLine: 0 };

const str = (obj: Record<string, unknown>, ...keys: string[]): string => {
  for (const k of keys) {
    const v = obj[k];
    if (typeof v === "string" && v.trim() !== "") return v;
  }
  return "";
};

const int = (obj: Record<string, unknown>, key: string): number => {
  const v = obj[key];
  return typeof v === "number" && Number.isFinite(v) && v > 0 ? Math.floor(v) : 0;
};

export function parseToolInput(input: string): ToolInputFields {
  if (input.trim() === "") return EMPTY;
  let parsed: unknown;
  try {
    parsed = JSON.parse(input);
  } catch {
    return EMPTY;
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return EMPTY;
  const o = parsed as Record<string, unknown>;
  const offset = int(o, "offset");
  const limit = int(o, "limit");
  const start = int(o, "start_line") || offset;
  const end = int(o, "end_line") || (start > 0 && limit > 0 ? start + limit - 1 : 0);
  return {
    filePath: str(o, "file_path", "path", "filePath", "target_file"),
    command: str(o, "command", "cmd"),
    pattern: str(o, "pattern", "query", "regex", "q"),
    directory: str(o, "directory", "dir", "search_path"),
    url: str(o, "url"),
    description: str(o, "description"),
    startLine: start,
    endLine: end,
  };
}
