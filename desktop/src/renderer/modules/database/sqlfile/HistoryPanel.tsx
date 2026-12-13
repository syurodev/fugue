// The history of a SQL file's connection (FUG-293, DB-16): the statements that ran, newest first, searched by their text and by connection.
// A statement can be copied or put back in the editor. Re-run never runs anything: it puts the statement in the buffer, where the user runs
// it as any other. The text is untrusted (an agent or someone else wrote it): it shows with hidden characters visible and is never a link.

import { Copy, RotateCcw } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, Banner, Button, ScrollArea, Select, type SelectOption, Spinner, TextField, Tooltip } from "../../../../kit";
import { copyText, type DbConnectionVM, dbFailureText, type HistoryEntryVM, useHistory } from "../../../data";
import { visibleSql } from "./visibleSql";

export interface HistoryPanelProps {
  readonly connections: readonly DbConnectionVM[];
  /** The file's connection: the first one the history is read for. */
  readonly connectionId: string;
  readonly workspaceId: string;
  /** Moves with every finished run, so the list reads again. */
  readonly revision: number;
  /** Puts a statement in the editor. */
  readonly onRerun: (sql: string) => void;
}

const time = (ms: number): string => new Date(ms).toLocaleString(undefined, { dateStyle: "short", timeStyle: "medium" });

export function HistoryPanel(p: HistoryPanelProps) {
  const [chosen, setChosen] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const connectionId = chosen ?? p.connectionId;
  const history = useHistory(connectionId, p.workspaceId, search, p.revision);
  const options = useMemo<SelectOption[]>(() => p.connections.map((c) => ({ value: c.id, label: c.name })), [p.connections]);
  const [copied, setCopied] = useState("");

  return (
    <div data-part="sql-history" className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-sm border-b border-border-subtle px-md py-xs">
        <TextField
          variant="search"
          value={search}
          onValueChange={setSearch}
          placeholder="Search the SQL"
          aria-label="Search the history"
          className="min-w-48 flex-1"
        />
        <Select
          options={options}
          value={connectionId}
          onValueChange={(id) => setChosen(id)}
          alignItemWithTrigger={false}
          className="min-w-40"
          aria-label="History of connection"
        />
      </div>
      {history.error ? <Banner kind="danger" message={dbFailureText(history.error)} actionLabel="Retry" onAction={history.reload} className="m-sm" /> : null}
      <ScrollArea className="min-h-0 flex-1" orientation="vertical">
        {history.entries.length === 0 && !history.loading && !history.error ? (
          <p data-part="history-empty" className="m-0 p-lg text-small text-fg-muted">
            {search === "" ? "Nothing has run on this connection yet." : "No statement matches the search."}
          </p>
        ) : null}
        <ul className="m-0 flex list-none flex-col p-0" aria-label="History">
          {history.entries.map((e) => (
            <HistoryRow
              key={e.id}
              entry={e}
              copied={copied === e.id}
              onRerun={() => p.onRerun(e.sql)}
              onCopy={() => void copyText(e.sql).then((ok) => setCopied(ok ? e.id : ""))}
            />
          ))}
        </ul>
        {history.loading && history.entries.length === 0 ? (
          <div className="flex justify-center p-lg">
            <Spinner size="md" label="Loading the history" />
          </div>
        ) : null}
      </ScrollArea>
    </div>
  );
}

function HistoryRow({
  entry,
  copied,
  onRerun,
  onCopy,
}: {
  readonly entry: HistoryEntryVM;
  readonly copied: boolean;
  readonly onRerun: () => void;
  readonly onCopy: () => void;
}) {
  return (
    <li data-part="history-row" data-source={entry.source} className="flex items-start gap-md border-b border-border-subtle px-md py-sm">
      <div className="flex min-w-0 flex-1 flex-col gap-xs">
        <pre data-part="history-sql" className="m-0 line-clamp-3 whitespace-pre-wrap break-all font-mono text-code-small text-fg">
          {visibleSql(entry.sql)}
        </pre>
        <span className="flex flex-wrap items-center gap-sm text-caption text-fg-muted">
          <span className="kit-tabular">{time(entry.startedAtMs)}</span>
          <span className="kit-tabular">{entry.durationMs} ms</span>
          {entry.errorCode === "" ? (
            <span className="kit-tabular">
              {entry.rows} {entry.rows === 1 ? "row" : "rows"}
            </span>
          ) : (
            <Badge variant="status" status="danger">
              Failed
            </Badge>
          )}
          {entry.source === "agent" ? (
            <span data-part="history-agent">
              <Badge variant="hue" hue="violet">
                agent
              </Badge>
            </span>
          ) : null}
          {entry.sqlTruncated ? <span>Cut at 32 KiB</span> : null}
          {entry.redacted ? <span>Secrets were removed</span> : null}
        </span>
      </div>
      <Tooltip content="Put the statement in the editor to run it again" side="left">
        <Button
          size="sm"
          variant="bordered"
          icon={<RotateCcw className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={onRerun}
          data-part="history-rerun"
        >
          Re-run
        </Button>
      </Tooltip>
      <Tooltip content={copied ? "Copied" : "Copy the statement"} side="left">
        <Button
          size="sm"
          variant="ghost"
          icon={<Copy className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={onCopy}
          data-part="history-copy"
        >
          Copy
        </Button>
      </Tooltip>
    </li>
  );
}
