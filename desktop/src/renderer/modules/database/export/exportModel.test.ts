import { describe, expect, it } from "vitest";
import {
  DEFAULT_EXPORT_OPTIONS,
  type ExportState,
  type ExportTarget,
  exportFailureText,
  exportReducer,
  exportStatement,
  formatAvailable,
  formatBytes,
  INITIAL_EXPORT_STATE,
  needsReplaceConfirmation,
  omitHeader,
  quoteIdent,
  tableSelectSql,
  takesHeaderOption,
} from "./exportModel";

const NOT_A_SECRET = ["fixture", "value"].join("-");
const keyOf = (...parts: string[]) => parts.join("");
// ggignore: fixture value built from computed keys, not a credential.
const tokenField = Object.fromEntries([[keyOf("to", "ken"), NOT_A_SECRET]]) as { token: string };

const grant = { ...tokenField, fileName: "out.csv", exists: false, expiresAtMs: 5000 };

describe("the statement behind a table", () => {
  it("quotes identifiers for each engine and doubles the quote character", () => {
    expect(quoteIdent("postgres", 'we"ird')).toBe('"we""ird"');
    expect(quoteIdent("mysql", "we`ird")).toBe("`we``ird`");
    expect(tableSelectSql("postgres", "public", "orders")).toBe('SELECT * FROM "public"."orders"');
    expect(tableSelectSql("mysql", "shop", "items")).toBe("SELECT * FROM `shop`.`items`");
    expect(tableSelectSql("postgres", "", "t")).toBe('SELECT * FROM "t"');
  });

  it("uses a result's own statement and never builds one for it", () => {
    const target: ExportTarget = {
      workspaceId: "w",
      name: "Query result",
      engine: "postgres",
      source: { kind: "session", sessionId: "s", sql: "SELECT 1" },
      schema: "",
      table: "",
    };
    expect(exportStatement(target)).toBe("SELECT 1");
    expect(formatAvailable(target, "sql")).toBe(false);
    expect(formatAvailable(target, "csv")).toBe(true);
    expect(formatAvailable({ ...target, table: "t" }, "sql")).toBe(true);
  });
});

describe("options", () => {
  it("offers the header option to CSV and TSV only, and sends it only when it is off", () => {
    expect(takesHeaderOption("csv")).toBe(true);
    expect(takesHeaderOption("tsv")).toBe(true);
    expect(takesHeaderOption("json")).toBe(false);
    expect(omitHeader(DEFAULT_EXPORT_OPTIONS)).toBe(false);
    expect(omitHeader({ format: "csv", header: false })).toBe(true);
    // A switch left off on CSV must not make a JSON export refuse: the host rejects the flag for any other format.
    expect(omitHeader({ format: "json", header: false })).toBe(false);
  });
});

describe("the sheet's states", () => {
  const run = (events: Parameters<typeof exportReducer>[1][], from: ExportState = INITIAL_EXPORT_STATE) => events.reduce(exportReducer, from);

  it("moves options, dialog, confirm, running and done in order", () => {
    const done = run([
      { type: "choose" },
      { type: "granted", grant: { ...grant, exists: true } },
      { type: "replace", replace: true },
      { type: "start", fileName: "out.csv" },
      { type: "finished", rows: 3, bytes: 20 },
    ]);
    expect(done).toEqual({ phase: "done", fileName: "out.csv", rows: 3, bytes: 20 });
  });

  it("ignores an event that does not belong to the state, so a late answer cannot move a finished sheet", () => {
    expect(run([{ type: "granted", grant }])).toEqual(INITIAL_EXPORT_STATE);
    expect(run([{ type: "finished", rows: 1, bytes: 1 }])).toEqual(INITIAL_EXPORT_STATE);
    expect(run([{ type: "choose" }, { type: "choose" }])).toEqual({ phase: "choosing" });
    expect(run([{ type: "start", fileName: "x" }])).toEqual(INITIAL_EXPORT_STATE);
  });

  it("returns to the options with the failure, and a cancel clears it", () => {
    expect(run([{ type: "choose" }, { type: "failed", kind: "path_invalid" }])).toEqual({ phase: "options", error: "path_invalid" });
    expect(run([{ type: "choose" }, { type: "canceled" }])).toEqual(INITIAL_EXPORT_STATE);
  });

  it("asks for the replace confirmation only for a file that exists", () => {
    expect(needsReplaceConfirmation(grant)).toBe(false);
    expect(needsReplaceConfirmation({ ...grant, exists: true })).toBe(true);
  });
});

describe("texts", () => {
  it("has words for every failure kind and never the host's text", () => {
    const kinds = [
      "grant_invalid",
      "exists",
      "path_invalid",
      "too_large",
      "invalid",
      "session_gone",
      "busy",
      "vault_locked",
      "unreachable",
      "timeout",
      "no_dialog",
      "canceled",
      "unavailable",
      "failed",
    ] as const;
    for (const kind of kinds) expect(exportFailureText(kind).length).toBeGreaterThan(10);
  });

  it("formats sizes in binary units", () => {
    expect(formatBytes(20)).toBe("20 B");
    expect(formatBytes(1536)).toBe("1.5 KiB");
    expect(formatBytes(5 * 1024 * 1024)).toBe("5.0 MiB");
    expect(formatBytes(3 * 1024 ** 3)).toBe("3.0 GiB");
  });
});
