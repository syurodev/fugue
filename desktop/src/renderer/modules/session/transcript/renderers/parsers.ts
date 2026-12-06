import type { ToolResultContext } from "./types";

/** Normalized tabular dataset extracted from a tool result. */
export interface TabularPayload {
  readonly columns: readonly string[];
  readonly rows: readonly (readonly unknown[])[];
  readonly totalRows: number;
  readonly truncated: boolean;
}

/** Parsed error details extracted from a failed tool result or MCP error JSON. */
export interface McpErrorPayload {
  readonly code?: string;
  readonly message: string;
  readonly details?: unknown;
}

const FAILED_STATUSES = new Set(["failed", "error", "errored", "denied", "cancelled", "canceled", "timeout"]);

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

/** Parses a JSON string safely without throwing. */
export function parseJsonPayload(text: string): { readonly ok: true; readonly value: unknown } | { readonly ok: false } {
  const trimmed = text.trim();
  if (!trimmed) return { ok: false };
  try {
    return { ok: true, value: JSON.parse(trimmed) };
  } catch {
    return { ok: false };
  }
}

function buildTabularPayload(columns: readonly string[], allRows: readonly (readonly unknown[])[], maxRows: number): TabularPayload {
  const limit = Math.max(0, Math.floor(maxRows));
  const totalRows = allRows.length;
  const truncated = totalRows > limit;
  const rows = truncated ? allRows.slice(0, limit) : allRows;
  return { columns, rows, totalRows, truncated };
}

function parseExplicitTabular(obj: Record<string, unknown>, maxRows: number): TabularPayload | null {
  const { columns, rows } = obj;
  if (!Array.isArray(columns) || columns.length === 0 || !columns.every((col): col is string => typeof col === "string")) {
    return null;
  }
  if (!Array.isArray(rows)) return null;
  if (rows.length === 0) {
    return buildTabularPayload(columns, [], maxRows);
  }
  if (rows.every((row): row is unknown[] => Array.isArray(row))) {
    const normalized = rows.map((row) => columns.map((_, idx) => row[idx]));
    return buildTabularPayload(columns, normalized, maxRows);
  }
  if (rows.every((row): row is Record<string, unknown> => isPlainObject(row))) {
    const normalized = rows.map((row) => columns.map((col) => row[col]));
    return buildTabularPayload(columns, normalized, maxRows);
  }
  return null;
}

function parseUniformObjectArray(items: readonly unknown[], maxRows: number): TabularPayload | null {
  if (items.length === 0) return null;
  const first = items[0];
  if (!isPlainObject(first)) return null;
  const columns = Object.keys(first);
  if (columns.length === 0) return null;

  const rows: unknown[][] = [];
  for (const item of items) {
    if (!isPlainObject(item)) return null;
    if (Object.keys(item).length !== columns.length) return null;
    for (const col of columns) {
      if (!Object.hasOwn(item, col)) return null;
    }
    rows.push(columns.map((col) => item[col]));
  }
  return buildTabularPayload(columns, rows, maxRows);
}

/**
 * Detects and normalizes tabular JSON payloads:
 * - `{ columns: string[], rows: unknown[][] | Record<string, unknown>[] }`
 * - Non-empty arrays of uniform plain JSON objects.
 */
export function parseTabularPayload(text: string, maxRows = 100): TabularPayload | null {
  const parsed = parseJsonPayload(text);
  if (!parsed.ok) return null;

  if (Array.isArray(parsed.value)) {
    return parseUniformObjectArray(parsed.value, maxRows);
  }
  if (isPlainObject(parsed.value)) {
    return parseExplicitTabular(parsed.value, maxRows);
  }
  return null;
}

function toOptionalCode(value: unknown): string | undefined {
  if (typeof value === "string" && value.length > 0) return value;
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  return undefined;
}

function extractContentText(content: unknown): string | undefined {
  if (!Array.isArray(content)) return undefined;
  const parts: string[] = [];
  for (const entry of content) {
    if (isPlainObject(entry) && typeof entry.text === "string" && entry.text.trim().length > 0) {
      parts.push(entry.text.trim());
    }
  }
  return parts.length > 0 ? parts.join("\n") : undefined;
}

function buildErrorPayload(message: string, code?: string, details?: unknown): McpErrorPayload {
  return {
    ...(code !== undefined ? { code } : {}),
    message,
    ...(details !== undefined ? { details } : {}),
  };
}

/**
 * Extracts a structured error payload when `ctx.status` indicates failure
 * or when `ctx.text` is a JSON object with `{ error: ... }` or `{ isError: true, ... }`.
 */
export function parseMcpErrorPayload(ctx: ToolResultContext): McpErrorPayload | null {
  const parsed = parseJsonPayload(ctx.text);
  const obj = parsed.ok && isPlainObject(parsed.value) ? parsed.value : null;

  if (obj) {
    if ("error" in obj && obj.error !== undefined && obj.error !== null && obj.error !== false) {
      if (typeof obj.error === "string") {
        return buildErrorPayload(obj.error.trim() || "Tool execution failed", toOptionalCode(obj.code), obj.details ?? obj.data);
      }
      if (isPlainObject(obj.error)) {
        const message = (typeof obj.error.message === "string" && obj.error.message.trim()) || JSON.stringify(obj.error);
        const code = toOptionalCode(obj.error.code) ?? toOptionalCode(obj.code);
        const details = obj.error.details ?? obj.error.data ?? obj.details ?? obj.data;
        return buildErrorPayload(message, code, details);
      }
      const message = (typeof obj.message === "string" && obj.message.trim()) || extractContentText(obj.content) || "Tool execution failed";
      return buildErrorPayload(message, toOptionalCode(obj.code), obj.details ?? obj.data);
    }

    if (obj.isError === true) {
      const message = (typeof obj.message === "string" && obj.message.trim()) || extractContentText(obj.content) || ctx.text.trim() || "Tool execution failed";
      const code = toOptionalCode(obj.code);
      const details = obj.details ?? obj.data;
      return buildErrorPayload(message, code, details);
    }
  }

  const normalizedStatus = ctx.status.trim().toLowerCase();
  if (FAILED_STATUSES.has(normalizedStatus)) {
    const message = (obj && typeof obj.message === "string" && obj.message.trim()) || ctx.text.trim() || `Tool ${ctx.toolName} ${normalizedStatus}`;
    const code = obj ? toOptionalCode(obj.code) : undefined;
    const details = obj ? (obj.details ?? obj.data) : undefined;
    return buildErrorPayload(message, code, details);
  }

  return null;
}

function formatCsvCell(value: unknown): string {
  if (value === null || value === undefined) return "";
  const raw = typeof value === "string" || typeof value === "number" || typeof value === "boolean" ? String(value) : JSON.stringify(value);
  if (raw.includes(",") || raw.includes('"') || raw.includes("\n") || raw.includes("\r")) {
    return `"${raw.replaceAll('"', '""')}"`;
  }
  return raw;
}

/** Serializes a `TabularPayload` to RFC 4180 CSV. */
export function serializeTabularCsv(data: TabularPayload): string {
  if (data.columns.length === 0) return "";
  const header = data.columns.map(formatCsvCell).join(",");
  const lines = data.rows.map((row) => data.columns.map((_, idx) => formatCsvCell(row[idx])).join(","));
  return [header, ...lines].join("\n");
}

/** Serializes a `TabularPayload` to formatted JSON records. */
export function serializeTabularJson(data: TabularPayload): string {
  const records = data.rows.map((row) => {
    const record: Record<string, unknown> = {};
    for (let i = 0; i < data.columns.length; i++) {
      const col = data.columns[i];
      if (col !== undefined) {
        record[col] = row[i] ?? null;
      }
    }
    return record;
  });
  return JSON.stringify(records, null, 2);
}
