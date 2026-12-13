// The results under the editor (FUG-293): one tab per result set, in the kit's document tabs. A tab can be pinned; a new run replaces the tabs that
// are not pinned, and a pinned tab shows a pin. The tab itself is ResultTabView.

import { AlertCircle, Pin, PinOff, Table2 } from "lucide-react";
import { useState } from "react";
import { Banner, DocumentTabs, IconButton, ServerText, Tooltip } from "../../../../kit";
import { type DbFailure, dbFailureText, type FullCellVM, visibleText } from "../../../data";
import type { DbEngineSpec } from "../engines";
import { ResultTabView } from "./ResultTabView";
import type { ResultTab } from "./resultTabs";
import type { RunnerSnapshot, SqlFileRunner } from "./SqlFileRunner";

export interface ResultsPanelProps {
  readonly runner: SqlFileRunner;
  readonly snapshot: RunnerSnapshot;
  readonly spec: DbEngineSpec | undefined;
  readonly onExport: (tab: ResultTab) => void;
  readonly onJump: (tab: ResultTab) => void;
  readonly loadCell: (tab: ResultTab, row: number, col: number) => Promise<FullCellVM>;
}

const iconClass = "size-[var(--icon-sm)]";

export function ResultsPanel({ runner, snapshot, spec, onExport, onJump, loadCell }: ResultsPanelProps) {
  const { tabs, activeId } = snapshot.tabs;
  const active = tabs.find((t) => t.id === activeId) ?? tabs[0];
  const [loading, setLoading] = useState<string | null>(null);

  const docTabs = tabs.map((t) => ({
    id: t.id,
    label: t.title,
    title: visibleText(t.sql.replace(/\s+/g, " ").slice(0, 200), 200),
    icon: t.result.error ? (
      <AlertCircle className="size-[var(--icon-sm)] text-status-danger" strokeWidth={1.5} aria-hidden />
    ) : t.pinned ? (
      <Pin data-part="pin-icon" className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
    ) : (
      <Table2 className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
    ),
  }));

  return (
    <div data-part="sql-results" className="flex min-h-0 flex-1 flex-col">
      {snapshot.failure ? <FailureBanner failure={snapshot.failure} /> : null}
      {snapshot.tx.lost ? (
        <Banner
          kind="warning"
          message="The transaction was lost with the connection. Nothing it changed was committed."
          dismissible
          onDismiss={() => runner.seenLost()}
          className="m-sm w-auto"
        />
      ) : null}
      {snapshot.schemaNotice !== null ? (
        <Banner
          kind="warning"
          message={
            <span data-part="schema-notice">
              The schema could not be selected. The server said: <ServerText text={snapshot.schemaNotice} mono max={400} />
            </span>
          }
          className="m-sm w-auto"
        />
      ) : null}
      {tabs.length === 0 ? (
        <p data-part="results-empty" className="m-0 p-lg text-small text-fg-muted">
          Run a statement to see its result here.
        </p>
      ) : (
        <>
          <div className="flex items-center border-b border-border-subtle">
            <DocumentTabs
              aria-label="Results"
              stripPart="result-tabs"
              tabPart="result-tab"
              className="min-w-0 flex-1"
              headerClassName="ps-xs"
              value={active?.id ?? ""}
              onValueChange={(id) => runner.select(id)}
              onClose={(id) => runner.closeResult(id)}
              tabs={docTabs}
            />
            {active ? (
              <Tooltip content={active.pinned ? "Unpin this result: the next run replaces it" : "Pin this result: the next run keeps it"} side="bottom">
                <IconButton
                  size="sm"
                  variant="ghost"
                  label={active.pinned ? "Unpin result" : "Pin result"}
                  aria-pressed={active.pinned}
                  data-part="pin-toggle"
                  onClick={() => runner.pin(active.id)}
                  icon={
                    active.pinned ? <PinOff className={iconClass} strokeWidth={1.5} aria-hidden /> : <Pin className={iconClass} strokeWidth={1.5} aria-hidden />
                  }
                />
              </Tooltip>
            ) : null}
          </div>
          {active && spec ? (
            <ResultTabView
              key={active.id}
              tab={active}
              spec={spec}
              loadingMore={loading === active.id}
              onLoadMore={(id) => {
                setLoading(id);
                void runner.loadMore(id).finally(() => setLoading((now) => (now === id ? null : now)));
              }}
              onExport={onExport}
              onJump={() => onJump(active)}
              loadCell={loadCell}
            />
          ) : null}
        </>
      )}
    </div>
  );
}

function FailureBanner({ failure }: { readonly failure: DbFailure }) {
  return <Banner kind="danger" message={dbFailureText(failure)} className="m-sm w-auto" />;
}
