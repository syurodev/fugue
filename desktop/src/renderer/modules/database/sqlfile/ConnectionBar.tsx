// The connection bar of a `.sql` file (FUG-293): the connection (with its color and label), the database and the schema, Run, Run All and Stop,
// the transaction the session holds, and the history. Everything that differs between engines comes from the engine's spec.

import { FastForward, History, Play, Square } from "lucide-react";
import { Badge, Button, Select, type SelectOption, ServerText, Tooltip } from "../../../../kit";
import type { DbConnectionVM } from "../../../data";
import type { DbEngineSpec } from "../engines";
import { dotClass, envBadge } from "../model/databaseLabels";
import type { RunnerSnapshot } from "./SqlFileRunner";
import { canCommit, canRollback, txIndicator } from "./txMachine";

export interface ConnectionBarProps {
  readonly connections: readonly DbConnectionVM[];
  readonly conn: DbConnectionVM | undefined;
  readonly spec: DbEngineSpec | undefined;
  readonly schemas: readonly string[];
  readonly schema: string;
  readonly snapshot: RunnerSnapshot;
  /** The editor is on screen. */
  readonly canRun: boolean;
  readonly historyOpen: boolean;
  readonly onConnection: (id: string) => void;
  readonly onSchema: (schema: string) => void;
  readonly onRun: () => void;
  readonly onRunAll: () => void;
  readonly onStop: () => void;
  readonly onCommit: () => void;
  readonly onRollback: () => void;
  readonly onHistory: () => void;
}

/** Why Run is off, in words, or null when it is on. */
export function runBlockedReason(p: Pick<ConnectionBarProps, "conn" | "canRun" | "snapshot">): string | null {
  if (!p.conn) return "Choose a connection to run this file.";
  if (p.snapshot.busy) return "Another statement is still running on this connection. Run is back when it ends.";
  if (p.snapshot.ask !== null) return "Confirm or cancel the warning first.";
  if (p.snapshot.stop !== null) return "Choose Continue or Stop first.";
  if (!p.canRun) return "The file is not open in the editor, so there is nothing to run.";
  return null;
}

const iconClass = "size-[var(--icon-sm)]";

/** The select has no way to choose the empty string, so the connection's own schema is this word in the list. */
const DEFAULT_CHOICE = "\u0000default";

export function ConnectionBar(p: ConnectionBarProps) {
  const { conn, spec, snapshot } = p;
  const running = snapshot.phase === "running" || snapshot.phase === "opening";
  const tx = txIndicator(snapshot.tx);
  const badge = conn ? envBadge(conn.envLabel) : null;
  const paint = conn ? dotClass(conn.color) : undefined;
  const blocked = runBlockedReason(p);
  const holds = snapshot.tx.state.open || snapshot.tx.state.failed;

  const connectionOptions: SelectOption[] = p.connections.map((c) => ({ value: c.id, label: c.name, detail: c.envLabel }));
  const schemaOptions: SelectOption[] = [
    { value: DEFAULT_CHOICE, label: spec ? `Default (${spec.sqlFile.defaultSchema(conn?.database ?? "")})` : "Default" },
    ...p.schemas.map((s) => ({ value: s, label: s })),
  ];

  return (
    <div data-part="sql-bar" data-tx={tx} className="flex flex-wrap items-center gap-x-sm gap-y-xs border-b border-border-subtle px-md py-xs">
      <span aria-hidden data-part="db-color-dot" className={`size-2.5 shrink-0 rounded-full ${paint ?? "border border-border-subtle"}`} />
      <Tooltip
        content={holds ? "Commit or roll back the open transaction before choosing another connection." : "The connection this file runs on."}
        side="bottom"
      >
        <span className="inline-flex">
          <Select
            options={connectionOptions}
            value={conn?.id ?? null}
            placeholder="Choose a connection"
            disabled={holds || running}
            alignItemWithTrigger={false}
            onValueChange={(id) => id && p.onConnection(id)}
            className="min-w-32 max-w-56"
            aria-label="Connection"
          />
        </span>
      </Tooltip>
      {badge && conn ? (
        <span data-part="db-env" data-env={conn.envLabel}>
          <Badge {...badge}>
            <ServerText text={conn.envLabel} className="break-normal" max={16} />
          </Badge>
        </span>
      ) : null}
      {conn && spec && spec.treeShape === "database-schema" ? (
        <span data-part="sql-database" className="inline-flex items-center gap-xs text-caption text-fg-muted">
          {spec.databaseLabel}
          {conn.database === "" ? <span className="text-fg">Server default</span> : <ServerText text={conn.database} mono className="text-fg" max={48} />}
        </span>
      ) : null}
      {conn && spec?.supportsSchemas ? (
        <Select
          options={schemaOptions}
          value={p.schema === "" ? DEFAULT_CHOICE : p.schema}
          disabled={running}
          alignItemWithTrigger={false}
          onValueChange={(s) => p.onSchema(s === null || s === DEFAULT_CHOICE ? "" : s)}
          className="min-w-28 max-w-44"
          aria-label={spec.sqlFile.schemaLabel}
        />
      ) : null}
      <span className="ms-auto inline-flex items-center gap-sm">
        {tx !== "none" ? (
          <span data-part="tx-open" className="inline-flex items-center gap-sm">
            <Badge variant="status" status={tx === "failed" ? "danger" : "warning"}>
              {tx === "failed" ? "Transaction failed" : "Transaction open"}
            </Badge>
            <Button size="sm" variant="bordered" disabled={!canCommit(snapshot.tx)} onClick={p.onCommit}>
              Commit
            </Button>
            <Button size="sm" variant="bordered" disabled={!canRollback(snapshot.tx)} onClick={p.onRollback}>
              Rollback
            </Button>
          </span>
        ) : null}
        {running ? (
          <Button size="sm" variant="danger" icon={<Square className={iconClass} strokeWidth={1.5} aria-hidden />} onClick={p.onStop}>
            Stop
          </Button>
        ) : null}
        <Tooltip content={blocked ?? "Run the statement at the cursor, or the selection."} shortcut="Mod+Enter" side="bottom">
          <span className="inline-flex" data-part="run-wrap" data-blocked={blocked ? "true" : undefined}>
            <Button
              size="sm"
              variant="primary"
              disabled={blocked !== null || running}
              icon={<Play className={iconClass} strokeWidth={1.5} aria-hidden />}
              onClick={p.onRun}
            >
              Run
            </Button>
          </span>
        </Tooltip>
        <Tooltip content={blocked ?? "Run every statement of the file, one by one."} shortcut="Mod+Shift+Enter" side="bottom">
          <span className="inline-flex">
            <Button
              size="sm"
              variant="bordered"
              disabled={blocked !== null || running}
              icon={<FastForward className={iconClass} strokeWidth={1.5} aria-hidden />}
              onClick={p.onRunAll}
            >
              Run All
            </Button>
          </span>
        </Tooltip>
        <Tooltip content="Past runs on this connection" side="bottom">
          <Button
            size="sm"
            variant={p.historyOpen ? "secondary" : "ghost"}
            aria-pressed={p.historyOpen}
            icon={<History className={iconClass} strokeWidth={1.5} aria-hidden />}
            onClick={p.onHistory}
          >
            History
          </Button>
        </Tooltip>
      </span>
    </div>
  );
}
