import { Banner, Button, DiffBlock } from "../../../kit";
import type { TeamViewVM } from "../../data";
import { useTeamDiff } from "../../data";
import { parseDiffFiles } from "./diffFiles";
import { failureText, LOCKED_NOTICE } from "./teamText";

export interface ReviewPaneProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  readonly onBack: () => void;
  readonly onOpenInbox: (request: string) => void;
}

/** The team's combined diff before it is integrated; the decision itself is the approval in the Inbox. */
export function ReviewPane({ teamId, view, onBack, onOpenInbox }: ReviewPaneProps) {
  const diff = useTeamDiff(teamId, "", !view.vaultLocked);
  const files = parseDiffFiles(diff.data?.diffText ?? "");
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="team-review">
      <div className="flex items-center gap-sm border-b border-border px-md py-xs">
        <Button size="xs" variant="ghost" onClick={onBack}>
          ‹ Back
        </Button>
        <span className="text-label text-fg">Review &amp; integrate</span>
        <Button size="xs" variant="primary" onClick={() => onOpenInbox(view.pendingRequestId)}>
          Open in Inbox
        </Button>
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-md overflow-auto p-md">
        {view.vaultLocked ? <Banner kind="warning" message={LOCKED_NOTICE} /> : null}
        {diff.error ? <Banner kind="danger" message={failureText(diff.error)} /> : null}
        {!view.vaultLocked && !diff.isLoading && files.length === 0 && !diff.error ? (
          <p className="m-0 text-small text-fg-muted">No changes to review.</p>
        ) : null}
        {files.map((f) => (
          <DiffBlock key={f.path} filePath={f.path} lines={f.lines} />
        ))}
      </div>
    </div>
  );
}
