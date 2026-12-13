import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { DbConnectionVM, RunResultVM } from "../../../data";
import { ENGINES } from "../engines/registry";
import type { DbEngineSpec } from "../engines/types";
import { ConnectionBar, type ConnectionBarProps, runBlockedReason } from "./ConnectionBar";
import { ResultsPanel } from "./ResultsPanel";
import { RunWarningDialog } from "./RunWarningDialog";
import { applyRun, NO_TABS, type ResultTab, togglePin } from "./resultTabs";
import type { RunnerSnapshot } from "./SqlFileRunner";
import { SqlFileRunner } from "./SqlFileRunner";
import { NO_TX } from "./txMachine";

const conn = (extra: Partial<DbConnectionVM> = {}): DbConnectionVM =>
  ({
    id: "db-1",
    name: "Orders (RDS)",
    engine: "postgres",
    host: "h",
    port: 5432,
    database: "orders",
    user: "u",
    auth: "user_password",
    saveMode: "forever",
    sshConfigId: "",
    ssl: { mode: "require", caPath: "", certPath: "", keyPath: "" },
    envLabel: "prod",
    color: "#ef4444",
    comment: "",
    schemaFilter: [],
    sensitiveColumns: [],
    warnBeforeProdWrites: true,
    scope: "global",
    workspaceId: "",
    hasPassword: true,
    hasKeyPassword: false,
    prodLike: true,
    updatedAtMs: 0,
    ...extra,
  }) as DbConnectionVM;

const snapshot = (extra: Partial<RunnerSnapshot> = {}): RunnerSnapshot => ({
  phase: "idle",
  busy: false,
  tabs: NO_TABS,
  tx: NO_TX,
  ask: null,
  stop: null,
  failure: null,
  schemaNotice: null,
  runs: 0,
  jump: null,
  sessionId: "",
  liveQueryId: "",
  ...extra,
});

const noop = () => undefined;
const bar = (over: Partial<ConnectionBarProps> = {}): string => {
  const c = conn();
  return renderToStaticMarkup(
    createElement(ConnectionBar, {
      connections: [c],
      conn: c,
      spec: ENGINES.get("postgres"),
      schemas: ["public", "audit"],
      schema: "",
      snapshot: snapshot(),
      canRun: true,
      historyOpen: false,
      onConnection: noop,
      onSchema: noop,
      onRun: noop,
      onRunAll: noop,
      onStop: noop,
      onCommit: noop,
      onRollback: noop,
      onHistory: noop,
      ...over,
    }),
  );
};

describe("the connection bar", () => {
  it("shows the connection's label and color, the database, Run, Run All and History", () => {
    const html = bar();
    expect(html).toContain('data-part="sql-bar"');
    expect(html).toContain('data-env="prod"');
    expect(html).toContain("bg-red-500");
    expect(html).toContain("orders");
    expect(html).toContain(">Run<");
    expect(html).toContain("Run All");
    expect(html).toContain("History");
    expect(html).not.toContain("Transaction open");
    expect(html).not.toContain(">Stop<");
  });

  it("shows Transaction open with Commit and Rollback while the session holds one", () => {
    const html = bar({ snapshot: snapshot({ tx: { state: { open: true, failed: false, running: false }, lost: false }, sessionId: "s" }) });
    expect(html).toContain("Transaction open");
    expect(html).toContain("Commit");
    expect(html).toContain("Rollback");
    expect(html).toContain('data-tx="open"');
  });

  it("says a failed transaction is failed, and lets only Rollback through", () => {
    const html = bar({ snapshot: snapshot({ tx: { state: { open: true, failed: true, running: false }, lost: false } }) });
    expect(html).toContain("Transaction failed");
    expect(html).toMatch(/<button[^>]*disabled[^>]*>(?:(?!<\/button>).)*Commit/s);
  });

  it("turns Run off for a busy host, with the reason for the tooltip, and shows no error", () => {
    const state = { conn: conn(), canRun: true, snapshot: snapshot({ busy: true }) };
    expect(runBlockedReason(state)).toMatch(/still running/);
    const html = bar({ snapshot: state.snapshot });
    expect(html).toContain('data-blocked="true"');
    expect(html).not.toContain('role="alert"');
  });

  it("explains each reason Run is off, and is on with a connection and text to run", () => {
    const base = { conn: conn(), canRun: true, snapshot: snapshot() };
    expect(runBlockedReason(base)).toBeNull();
    expect(runBlockedReason({ ...base, conn: undefined })).toMatch(/Choose a connection/);
    expect(runBlockedReason({ ...base, canRun: false })).toMatch(/not open in the editor/);
    expect(runBlockedReason({ ...base, snapshot: snapshot({ stop: { message: "", remaining: 1 } }) })).toMatch(/Continue or Stop/);
    expect(runBlockedReason({ ...base, snapshot: snapshot({ ask: { sql: "x", offset: 0, reasons: ["write"], connection: "c", label: "prod" } }) })).toMatch(
      /warning/,
    );
  });

  it("shows Stop while a statement runs", () => {
    expect(bar({ snapshot: snapshot({ phase: "running" }) })).toContain(">Stop<");
  });

  it("follows the engine's spec for the schema choice and the database, never the engine's name", () => {
    // An engine the app does not ship: another word for the choice, and the tree has no database level.
    const documents: DbEngineSpec = {
      ...ENGINES.get("postgres"),
      id: "documents",
      treeShape: "schemas",
      sqlFile: { ...ENGINES.get("postgres").sqlFile, schemaLabel: "Collection set", defaultSchema: () => "main" },
    };
    const html = bar({ spec: documents });
    expect(html).toContain("Collection set");
    expect(html).toContain("Default (main)");
    expect(html).not.toContain('data-part="sql-database"');
    expect(bar()).toContain('data-part="sql-database"');
    expect(bar()).toContain("Default (public)");
  });
});

describe("the results panel", () => {
  const result = (extra: Partial<RunResultVM> = {}): RunResultVM => ({
    columns: [{ name: "id", typeName: "int4", nullable: undefined, sourceSchema: "", sourceTable: "", sourceColumn: "" }],
    rows: [],
    hasMore: false,
    durationMs: 3,
    error: null,
    index: 0,
    kind: "read",
    start: 0,
    end: 8,
    warnings: [],
    cut: false,
    rowsAffected: null,
    notices: [],
    ...extra,
  });
  const tab = (id: string, pinned = false, extra: Partial<RunResultVM> = {}): ResultTab => {
    const r = result(extra);
    return {
      id,
      title: `Result ${id}`,
      pinned,
      run: 1,
      queryId: "q",
      sql: "SELECT 1",
      result: r,
      grid: { queryId: "q", columns: r.columns, rows: [], hasMore: false, capped: false, error: null },
      pageable: false,
    };
  };
  const panel = (tabs: ResultTab[], activeId: string | null) => {
    const runner = new SqlFileRunner(
      {
        openSession: async () => "s",
        closeSession: async () => undefined,
        run: async () => ({ queryId: "", results: [] }),
        cancel: async () => false,
        fetchPage: async () => result(),
        transactionState: async () => ({ open: false, failed: false, running: false }),
        commit: async () => NO_TX.state,
        rollback: async () => NO_TX.state,
        schedule: () => noop,
        newId: () => "i",
      },
      { connectionId: "", workspaceId: "", schema: "", schemaStatement: () => "", docText: () => "", connection: "", label: "" },
    );
    return renderToStaticMarkup(
      createElement(ResultsPanel, {
        runner,
        snapshot: snapshot({ tabs: { tabs, activeId } }),
        spec: ENGINES.get("postgres"),
        onExport: noop,
        onJump: noop,
        loadCell: () => Promise.reject(new Error("no")),
      }),
    );
  };

  it("shows a pin on a pinned tab and none on the others, in the default tab style", () => {
    const html = panel(togglePin(applyRun(NO_TABS, [tab("1"), tab("2")]), "2").tabs as ResultTab[], "2");
    expect(html).toContain('data-part="result-tabs"');
    expect(html.match(/data-part="pin-icon"/g)).toHaveLength(1);
    expect(html).toContain("Unpin");
    expect(html).toContain('data-variant="default"');
  });

  it("turns Export off for a result whose statement is not known, and leaves it on for one that is", () => {
    const known = tab("1");
    const unknown = { ...tab("2"), sql: "" };
    expect(panel([known], "1")).not.toContain('data-blocked="true"');
    expect(panel([unknown], "2")).toContain('data-part="export-wrap" data-blocked="true"');
  });

  it("says what to do when nothing has run", () => {
    expect(panel([], null)).toContain("Run a statement to see its result here.");
  });

  it("shows a server error as text, with hidden characters visible and no link", () => {
    const html = panel(
      [
        tab("1", false, {
          columns: [],
          error: { code: "database.query_failed", sqlState: "42P01", message: 'bad ‮ <a href="https://x.test">go</a>', position: 4 },
        }),
      ],
      "1",
    );
    expect(html).toContain("The server refused the statement");
    expect(html).toContain("&lt;U+202E&gt;");
    expect(html).toContain("&lt;a href=");
    expect(html).not.toContain("<a ");
    expect(html).toContain("Go to the error");
  });

  it("shows a notice as text and what a statement without rows did", () => {
    const html = panel([tab("1", false, { columns: [], kind: "write", rowsAffected: 3, notices: ["see https://example.test"], warnings: ["no_where"] })], "1");
    expect(html).toContain("3 rows affected.");
    expect(html).toContain("No WHERE clause: it applied to every row.");
    expect(html).toContain("see https://example.test");
    expect(html).not.toContain("<a ");
  });
});

describe("the prod warning dialog", () => {
  it("renders nothing while there is nothing to ask", () => {
    expect(renderToStaticMarkup(createElement(RunWarningDialog, { ask: null, onRunAnyway: noop, onCancel: noop }))).toBe("");
  });
});
