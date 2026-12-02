import { useState } from "react";
import { Banner, Button, DiffBlock } from "../../../kit";
import { channelThreads, type RecoverDecision, roleName, stateBadge, type TeamViewVM, useRecoverTask, useTeamDiff } from "../../data";
import { ChannelComposer } from "./ChannelPane";
import { parseDiffFiles } from "./diffFiles";
import { StateBadge } from "./TeamBadge";
import { failureText } from "./teamText";

export interface AgentDetailProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  readonly taskId: string;
  readonly onBack: () => void;
  readonly onOpenTranscript: (sessionId: string) => void;
}

const RECOVERY: readonly { readonly id: RecoverDecision; readonly label: string }[] = [
  { id: "resume", label: "Continue" },
  { id: "keep_diff", label: "Keep diff" },
  { id: "cancel", label: "Cancel" },
];

/** One agent: its goal, scope and dependencies, the diff it made, a direct message box and the recovery choice. */
export function AgentDetail({ teamId, view, taskId, onBack, onOpenTranscript }: AgentDetailProps) {
  const node = view.tasks.find((t) => t.taskId === taskId);
  const diff = useTeamDiff(teamId, taskId, node !== undefined && !view.vaultLocked);
  const recover = useRecoverTask();
  const [draft, setDraft] = useState("");
  const [error, setError] = useState("");
  if (!node) {
    return (
      <div className="flex flex-col gap-sm p-md">
        <Button size="xs" variant="ghost" onClick={onBack}>
          ‹ Back
        </Button>
        <Banner kind="warning" message="The host no longer lists this agent." />
      </div>
    );
  }
  const files = parseDiffFiles(diff.data?.diffText ?? "");
  const threads = channelThreads(view.tasks);
  const decide = async (decision: RecoverDecision) => {
    setError("");
    const result = await recover.run({ teamId, taskId, decision });
    if (!result.ok) setError(failureText(result.error));
  };
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="agent-detail" data-task={taskId}>
      <div className="flex items-center gap-sm border-b border-border px-md py-xs">
        <Button size="xs" variant="ghost" onClick={onBack}>
          ‹ Back
        </Button>
        <span className="truncate text-label text-fg">{roleName(node)}</span>
        <StateBadge style={stateBadge(node.state)} />
        {node.sessionId ? (
          <Button size="xs" variant="ghost" onClick={() => onOpenTranscript(node.sessionId)}>
            Open transcript
          </Button>
        ) : null}
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-md overflow-auto p-md">
        {node.state === "unknown" ? (
          <div className="flex flex-col gap-sm" data-part="recovery">
            <Banner kind="warning" message="The host lost track of this agent's outcome. Choose what happens next." />
            <span className="flex gap-xs">
              {RECOVERY.map((r) => (
                <Button key={r.id} size="xs" busy={recover.isPending} onClick={() => void decide(r.id)}>
                  {r.label}
                </Button>
              ))}
            </span>
          </div>
        ) : null}
        {error ? <Banner kind="danger" message={error} /> : null}
        <Field name="Goal" value={node.goal || "Sealed while the vault is locked."} />
        <Field name="Write scope" value={node.writeScope.length > 0 ? node.writeScope.join(", ") : "None"} />
        <Field name="Depends on" value={node.dependsOn.length > 0 ? node.dependsOn.join(", ") : "None"} />
        {node.failureCode ? <Field name="Failure" value={node.failureCode} /> : null}
        {diff.error ? <Banner kind="danger" message={failureText(diff.error)} /> : null}
        {files.map((f) => (
          <DiffBlock key={f.path} filePath={f.path} lines={f.lines} />
        ))}
        {diff.data?.diffTruncated ? <p className="m-0 text-small text-fg-muted">The diff is truncated.</p> : null}
      </div>
      <ChannelComposer
        teamId={teamId}
        thread={node.taskId}
        threads={threads}
        locked={view.vaultLocked}
        direct={node.taskId}
        draft={draft}
        label={`Message ${roleName(node)}…`}
        onDraft={setDraft}
      />
    </div>
  );
}

function Field({ name, value }: { readonly name: string; readonly value: string }) {
  return (
    <div className="flex flex-col gap-xxs">
      <span className="text-caption text-fg-muted">{name}</span>
      <span className="whitespace-pre-wrap break-words text-body text-fg">{value}</span>
    </div>
  );
}
