import { X } from "lucide-react";
import { useState } from "react";
import {
  Banner,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  DiffBlock,
  IconButton,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
} from "../../../kit";
import {
  channelThreads,
  formatElapsed,
  type RecoverDecision,
  roleName,
  stateBadge,
  type TeamViewVM,
  threadStatus,
  useRecoverTask,
  useTeamDiff,
} from "../../data";
import { AgentAvatar } from "./AgentAvatar";
import { ChannelComposer } from "./ChannelPane";
import { parseDiffFiles } from "./diffFiles";
import { StateBadge } from "./TeamBadge";
import { failureText } from "./teamText";

export interface AgentInspectorProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  readonly taskId: string;
  readonly onClose: () => void;
  readonly onOpenTranscript: (sessionId: string) => void;
}

const RECOVERY: readonly { readonly id: RecoverDecision; readonly label: string }[] = [
  { id: "resume", label: "Continue" },
  { id: "keep_diff", label: "Keep diff" },
  { id: "cancel", label: "Cancel" },
];

/** The agent picked on the canvas: overview, its diff, a direct message box and the recovery choice. */
export function AgentInspector({ teamId, view, taskId, onClose, onOpenTranscript }: AgentInspectorProps) {
  const node = view.tasks.find((t) => t.taskId === taskId);
  const diff = useTeamDiff(teamId, taskId, node !== undefined && !view.vaultLocked);
  const recover = useRecoverTask();
  const [draft, setDraft] = useState("");
  const [error, setError] = useState("");
  if (!node) {
    return (
      <Card size="sm" data-part="agent-inspector">
        <CardContent>
          <Banner kind="warning" message="The host no longer lists this agent." />
        </CardContent>
      </Card>
    );
  }
  const name = roleName(node);
  const files = parseDiffFiles(diff.data?.diffText ?? "");
  const decide = async (decision: RecoverDecision) => {
    setError("");
    const result = await recover.run({ teamId, taskId, decision });
    if (!result.ok) setError(failureText(result.error));
  };
  return (
    <Card size="sm" className="h-full" data-part="agent-inspector" data-task={taskId}>
      <CardHeader className="grid-cols-[auto_1fr_auto_auto] items-center gap-sm">
        <AgentAvatar name={name} tone={threadStatus(node.state).tone} size="default" />
        <div className="flex min-w-0 flex-col">
          <CardTitle className="truncate">{name}</CardTitle>
          <span className="truncate text-caption text-fg-muted">{[node.vendor, node.model].filter(Boolean).join(" · ")}</span>
        </div>
        <StateBadge style={stateBadge(node.state)} />
        <IconButton size="xs" variant="ghost" label="Close inspector" icon={<X className="size-[var(--icon-sm)]" strokeWidth={1.5} />} onClick={onClose} />
      </CardHeader>
      <CardContent className="flex min-h-0 flex-1 flex-col gap-sm">
        <ShadcnTabs defaultValue="overview" className="min-h-0 flex-1">
          <ShadcnTabsList variant="line">
            <ShadcnTabsTrigger value="overview">Overview</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="diff" disabled={view.vaultLocked}>
              Diff
            </ShadcnTabsTrigger>
          </ShadcnTabsList>
          <ShadcnTabsContent value="overview" className="flex min-h-0 flex-col gap-md overflow-auto pt-md">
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
            <div className="grid shrink-0 grid-cols-2 overflow-hidden rounded-md border border-border">
              <Stat name="Time" value={formatElapsed(node.elapsedMs)} />
              <Stat name="Attempt" value={String(node.attempt)} />
            </div>
            <Field name="Write scope" value={node.writeScope.length > 0 ? node.writeScope.join(", ") : "None"} />
            <Field name="Depends on" value={node.dependsOn.length > 0 ? node.dependsOn.join(", ") : "None"} />
            {node.accountId ? <Field name="Account" value={node.accountId} /> : null}
            {node.failureCode ? <Field name="Failure" value={node.failureCode} /> : null}
            {node.sessionId ? (
              <Button size="xs" variant="ghost" onClick={() => onOpenTranscript(node.sessionId)}>
                Open transcript
              </Button>
            ) : null}
          </ShadcnTabsContent>
          <ShadcnTabsContent value="diff" className="flex min-h-0 flex-col gap-sm overflow-auto pt-md">
            {diff.error ? <Banner kind="danger" message={failureText(diff.error)} /> : null}
            {!diff.isLoading && files.length === 0 && !diff.error ? <p className="m-0 text-small text-fg-muted">No changes yet.</p> : null}
            {files.map((f) => (
              <DiffBlock key={f.path} filePath={f.path} lines={f.lines} />
            ))}
            {diff.data?.diffTruncated ? <p className="m-0 text-small text-fg-muted">The diff is truncated.</p> : null}
          </ShadcnTabsContent>
        </ShadcnTabs>
      </CardContent>
      <ChannelComposer
        teamId={teamId}
        thread={node.taskId}
        threads={channelThreads(view.tasks)}
        locked={view.vaultLocked}
        direct={node.taskId}
        draft={draft}
        label={`Message ${name}…`}
        onDraft={setDraft}
      />
    </Card>
  );
}

function Field({ name, value }: { readonly name: string; readonly value: string }) {
  return (
    <div className="flex shrink-0 flex-col gap-xxs">
      <span className="text-caption uppercase text-fg-subtle">{name}</span>
      <span className="whitespace-pre-wrap break-words text-body text-fg">{value}</span>
    </div>
  );
}

function Stat({ name, value }: { readonly name: string; readonly value: string }) {
  return (
    <div className="flex flex-col gap-xxs border-border p-sm [&:nth-child(odd)]:border-r">
      <span className="text-caption uppercase text-fg-subtle">{name}</span>
      <span className="text-title text-fg">{value}</span>
    </div>
  );
}
