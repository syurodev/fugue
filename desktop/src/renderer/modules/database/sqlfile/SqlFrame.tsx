// The frame a `.sql` file gets in the File slot's editor (FUG-293): the connection bar above, the editor (given the SQL dialect, completion and Run
// as an extension, never forked), and the results or the history below. The runner behind it lives in the registry, so it keeps its session and
// its open transaction while another tab is on screen.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { SqlEditorProps } from "../../../../kit";
import {
  classifyDbError,
  DbFailure,
  type FullCellVM,
  runTarget,
  type SqlStatement,
  splitStatements,
  statementAt,
  useCompletion,
  useDbConnections,
  useHostData,
} from "../../../data";
import type { FileAddonFrameProps } from "../../../slot";
import { useEngines } from "../engines";
import { ExportSheetHost, openExport } from "../export";
import { ConnectionBar } from "./ConnectionBar";
import { completionNamespace } from "./completionNames";
import { errorOffset } from "./errorJump";
import { HistoryPanel } from "./HistoryPanel";
import { ResultsPanel } from "./ResultsPanel";
import { RunWarningDialog } from "./RunWarningDialog";
import type { ResultTab } from "./resultTabs";
import { StopDialog } from "./StopDialog";
import { useSqlRunner } from "./useSqlRunner";

export function SqlFrame({ slotId, tab, workspaceId, editor, editing, onTabChange, children }: FileAddonFrameProps) {
  const data = useHostData();
  const engines = useEngines();
  const connections = useDbConnections(workspaceId);
  const list = useMemo(() => connections.data?.connections ?? [], [connections.data]);
  const choice = tab.sql;
  const conn = list.find((c) => c.id === choice?.connectionId);
  const spec = conn ? engines.byWire(conn.engine) : undefined;
  // With no connection chosen yet the file still highlights: the first engine the app knows gives the dialect.
  const sqlSpec = (spec ?? engines.list[0])?.sqlFile;
  const schema = choice?.schema ?? "";
  const [historyOpen, setHistoryOpen] = useState(false);

  const completion = useCompletion(conn?.id ?? "", workspaceId, []);
  const schemaNames = useMemo(() => completion.schemas.map((s) => s.name), [completion.schemas]);
  const defaultSchema = schema !== "" ? schema : sqlSpec && conn ? sqlSpec.defaultSchema(conn.database) : undefined;

  const { runner, snapshot } = useSqlRunner(slotId, tab.path, {
    connectionId: conn?.id ?? "",
    workspaceId,
    schema,
    schemaStatement: sqlSpec?.schemaStatement ?? (() => ""),
    docText: editor.text,
    connection: conn?.name ?? "",
    label: conn?.envLabel ?? "",
  });

  const lexer = sqlSpec?.lexer ?? "postgres";
  const run = useCallback(() => {
    const handle = editor.handle();
    if (!handle) return;
    const target = runTarget(handle.text(), lexer, handle.selection());
    if (target) void runner.run({ text: target.text, start: target.from, end: target.to });
  }, [editor, lexer, runner]);
  const runAll = useCallback(() => {
    const items = splitStatements(editor.text(), lexer).map((s) => ({ text: s.text, start: s.start, end: s.end }));
    if (items.length > 0) void runner.runAll(items);
  }, [editor, lexer, runner]);
  const latest = useRef({ run, runAll });
  latest.current = { run, runAll };

  // The splitter reads the same text on every caret move: its result is kept for the text it was made from.
  const statementAtCaret = useMemo(() => {
    let text = "";
    let statements: SqlStatement[] = [];
    return (source: string, caret: number) => {
      if (source !== text) {
        statements = splitStatements(source, lexer);
        text = source;
      }
      const found = statementAt(statements, caret);
      return found ? { from: found.start, to: found.end } : null;
    };
  }, [lexer]);

  const sql = useMemo<SqlEditorProps | undefined>(() => {
    if (!sqlSpec) return undefined;
    return {
      dialect: sqlSpec.editorDialect,
      schema: completionNamespace(completion),
      defaultSchema,
      statementAt: statementAtCaret,
      onRun: () => latest.current.run(),
      onRunAll: () => latest.current.runAll(),
    };
  }, [sqlSpec, completion, defaultSchema, statementAtCaret]);

  // A statement failed and the server said where: the editor jumps there and marks it. The position is clamped by the runner.
  const jumped = useRef(0);
  useEffect(() => {
    const jump = snapshot.jump;
    if (!jump || jump.nonce === jumped.current) return;
    const handle = editor.handle();
    if (!handle) return;
    jumped.current = jump.nonce;
    handle.markError(jump.offset);
    handle.select(jump.offset, jump.offset);
  }, [snapshot.jump, editor]);

  const goToError = (t: ResultTab) => {
    const offset = errorOffset(editor.text(), t.result.start, t.result.end, t.result.error?.position ?? 0);
    const handle = editor.handle();
    if (offset === null || !handle) return;
    handle.markError(offset);
    handle.select(offset, offset);
  };

  const loadCell = (t: ResultTab, row: number, column: number): Promise<FullCellVM> =>
    t.queryId === snapshot.liveQueryId && snapshot.sessionId !== ""
      ? data.databaseQuery
          .fetchCell({ sessionId: snapshot.sessionId, workspaceId, queryId: t.queryId, row, column, resultIndex: t.result.index })
          .catch((e) => {
            throw classifyDbError(e);
          })
      : Promise.reject(new DbFailure("cursor_expired"));

  const exportResult = (t: ResultTab) => {
    if (!conn || snapshot.sessionId === "") return;
    openExport({
      workspaceId,
      name: "Query result",
      engine: conn.engine,
      source: { kind: "session", sessionId: snapshot.sessionId, sql: t.sql },
      schema: "",
      table: "",
    });
  };

  const canRun = editing;

  return (
    <div data-part="sql-frame" className="flex min-h-0 min-w-0 flex-1 flex-col">
      <ConnectionBar
        connections={list}
        conn={conn}
        spec={spec}
        schemas={schemaNames}
        schema={schema}
        snapshot={snapshot}
        canRun={canRun}
        historyOpen={historyOpen}
        onConnection={(id) => onTabChange({ sql: { connectionId: id, schema: "" } })}
        onSchema={(next) => conn && onTabChange({ sql: { connectionId: conn.id, schema: next } })}
        onRun={run}
        onRunAll={runAll}
        onStop={() => void runner.stop()}
        onCommit={() => void runner.commit()}
        onRollback={() => void runner.rollback()}
        onHistory={() => setHistoryOpen((open) => !open)}
      />
      <div className="flex min-h-0 min-w-0 flex-[3] flex-col">{children({ ...(sql ? { sql } : {}) })}</div>
      <div data-part="sql-lower" className="flex min-h-[10rem] min-w-0 flex-[2] flex-col border-t border-border-subtle">
        {historyOpen && conn ? (
          <HistoryPanel
            connections={list}
            connectionId={conn.id}
            workspaceId={workspaceId}
            revision={snapshot.runs}
            onRerun={(statement) => editor.handle()?.append(statement)}
          />
        ) : (
          <ResultsPanel runner={runner} snapshot={snapshot} spec={spec} onExport={exportResult} onJump={goToError} loadCell={loadCell} />
        )}
      </div>
      <RunWarningDialog ask={snapshot.ask} onRunAnyway={() => void runner.acknowledge()} onCancel={() => runner.dismissAsk()} />
      <StopDialog prompt={snapshot.stop} onAnswer={(go) => runner.answerStop(go)} />
      <ExportSheetHost />
    </div>
  );
}
