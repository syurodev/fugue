// The prod warning (FUG-293, DB-03): a write or DDL on a connection labelled prod, a statement the host cannot classify, or a session it cannot
// trust. The dialog names the connection, says why, and shows the whole statement with every hidden character made visible (the SQL may be
// someone else's). "Run anyway" is the user's confirmation and the only thing that sends the acknowledgment; closing the dialog sends nothing.

import { Badge, Button, Dialog, ScrollArea, ServerText } from "../../../../kit";
import { envBadge } from "../model/databaseLabels";
import { REASON_TEXT, type WarningAsk } from "./runAsk";
import { hasHiddenSql, visibleSql } from "./visibleSql";

export function RunWarningDialog({
  ask,
  onRunAnyway,
  onCancel,
}: {
  readonly ask: WarningAsk | null;
  readonly onRunAnyway: () => void;
  readonly onCancel: () => void;
}) {
  const badge = ask ? envBadge(ask.label) : null;
  const shown = ask ? visibleSql(ask.sql) : "";
  return (
    <Dialog
      open={ask !== null}
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
      variant="confirm"
      title="Run this on a production connection?"
      description="Nothing runs until you confirm."
      footer={
        <>
          <Button variant="secondary" onClick={onCancel} data-part="warning-cancel">
            Cancel
          </Button>
          <Button variant="danger" onClick={onRunAnyway} data-part="warning-run-anyway">
            Run anyway
          </Button>
        </>
      }
    >
      {ask ? (
        <div data-part="run-warning" className="flex flex-col gap-md">
          <p className="m-0 flex flex-wrap items-center gap-sm text-body text-fg">
            Connection
            <ServerText text={ask.connection} className="font-medium" />
            {badge ? (
              <Badge {...badge}>
                <ServerText text={ask.label} className="break-normal" max={16} />
              </Badge>
            ) : null}
          </p>
          <ul data-part="warning-reasons" className="m-0 list-disc ps-xl text-body text-fg">
            {ask.reasons.map((reason) => (
              <li key={reason} data-reason={reason}>
                {REASON_TEXT[reason]}
              </li>
            ))}
          </ul>
          <ScrollArea className="max-h-64 rounded-md border border-border-subtle bg-canvas-bg" orientation="both">
            <pre data-part="warning-sql" className="m-0 whitespace-pre-wrap break-all p-md font-mono text-code-small text-fg">
              {shown}
            </pre>
          </ScrollArea>
          {hasHiddenSql(ask.sql) ? (
            <p data-part="warning-hidden" className="m-0 text-caption text-status-warning">
              This statement contains hidden characters, shown as {"<U+XXXX>"}. Read it carefully before you run it.
            </p>
          ) : null}
        </div>
      ) : null}
    </Dialog>
  );
}
