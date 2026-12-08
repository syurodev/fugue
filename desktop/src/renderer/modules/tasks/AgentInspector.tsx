import { useState } from "react";
import {
  Banner,
  Button,
  DiffBlock,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  SheetCloseButton,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
  WriteScopeChips,
} from "../../../kit";
import {
  canFollowUp,
  canRestartTask,
  canStopTask,
  channelThreads,
  formatCost,
  formatElapsed,
  formatTokens,
  isSuperseded,
  type RecoverDecision,
  roleName,
  roleProfileLine,
  stateBadge,
  type TeamViewVM,
  threadStatus,
  useRecoverTask,
  useRestartTask,
  useTeamDiff,
} from "../../data";
import { AgentAvatar } from "./AgentAvatar";
import { ChannelComposer } from "./ChannelPane";
import { parseDiffFiles } from "./diffFiles";
import { FollowUpPopover } from "./FollowUpPopover";
import { StopConfirmPopover } from "./StopConfirm";
import { StateBadge } from "./TeamBadge";
import { failureCodeText, failureText } from "./teamText";

export interface AgentInspectorProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  readonly taskId: string;
  readonly onOpenTranscript: (sessionId: string) => void;
  /** Selects another agent in the board; a restart hands the sheet to the fresh attempt. */
  readonly onSelectTask?: (taskId: string) => void;
}

const RECOVERY: readonly { readonly id: RecoverDecision; readonly label: string }[] = [
  { id: "resume", label: "Continue" },
  { id: "keep_diff", label: "Keep diff" },
  { id: "cancel", label: "Cancel" },
];

/** The agent picked on the canvas, in a sheet: the stop/restart controls, overview, its diff, a direct message box and the recovery choice. */
export function AgentInspector({ teamId, view, taskId, onOpenTranscript, onSelectTask }: AgentInspectorProps) {
  const node = view.tasks.find((t) => t.taskId === taskId);
  const diff = useTeamDiff(teamId, taskId, node !== undefined && !view.vaultLocked);
  const recover = useRecoverTask();
  const restart = useRestartTask();
  const [draft, setDraft] = useState("");
  const [error, setError] = useState("");
  const [followUpOpen, setFollowUpOpen] = useState(false);
  if (!node) {
    return (
      <div className="flex flex-col gap-md p-lg" data-part="agent-inspector">
        <SheetHeader className="p-0">
          <SheetTitle className="min-w-0 flex-1">Agent</SheetTitle>
          <SheetCloseButton />
        </SheetHeader>
        <Banner kind="warning" message="The host no longer lists this agent." />
      </div>
    );
  }
  const name = node.name || roleName(node);
  const files = parseDiffFiles(diff.data?.diffText ?? "");
  const usage = node.usage;
  const restartable = canRestartTask(node) && !isSuperseded(node, view.tasks);
  const decide = async (decision: RecoverDecision) => {
    if (view.vaultLocked) return;
    setError("");
    const result = await recover.run({ teamId, taskId, decision });
    if (!result.ok) setError(failureText(result.error));
  };
  const restartTask = async () => {
    if (view.vaultLocked) return;
    setError("");
    const result = await restart.run({ teamId, taskId, expectedRevision: view.summary.lastSeq });
    if (!result.ok) {
      setError(failureText(result.error));
      return;
    }
    // The fresh attempt becomes the inspected agent, so the sheet follows the work.
    onSelectTask?.(result.value.taskId);
  };
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-md" data-part="agent-inspector" data-task={taskId}>
      <SheetHeader className="items-center">
        <AgentAvatar name={name} tone={threadStatus(node.state).tone} size="default" />
        <div className="flex min-w-0 flex-1 flex-col">
          <SheetTitle className="truncate">{name}</SheetTitle>
          <SheetDescription className="truncate">{roleProfileLine(node.vendor, node.model, node.effort)}</SheetDescription>
        </div>
        <StateBadge style={stateBadge(node.state)} />
        {canFollowUp(node, view.summary.state) ? (
          <FollowUpPopover
            teamId={teamId}
            teamState={view.summary.state}
            node={node}
            open={followUpOpen}
            onOpenChange={setFollowUpOpen}
            trigger={
              <Button size="xs" variant="bordered" disabled={view.vaultLocked}>
                Follow up
              </Button>
            }
          />
        ) : null}
        <SheetCloseButton />
      </SheetHeader>
      {/* The controls sit above the tabs, so Stop and Restart are reachable from the Diff tab too. */}
      {canStopTask(node) || restartable ? (
        <span className="flex shrink-0 items-center gap-xs px-lg" data-part="task-controls">
          {canStopTask(node) ? (
            <StopConfirmPopover
              teamId={teamId}
              taskId={node.taskId}
              taskName={name}
              expectedRevision={view.summary.lastSeq}
              onDone={() => setError("")}
              trigger={
                <Button size="sm" variant="danger" disabled={view.vaultLocked} title="Stop this agent. Its worktree and diff are kept.">
                  Stop
                </Button>
              }
            />
          ) : null}
          {restartable ? (
            <Button
              size="sm"
              variant="bordered"
              busy={restart.isPending}
              disabled={view.vaultLocked}
              onClick={() => void restartTask()}
              title="Queue a fresh attempt of this agent."
            >
              Restart
            </Button>
          ) : null}
        </span>
      ) : null}
      <ShadcnTabs defaultValue="overview" className="min-h-0 flex-1 gap-0 px-lg">
        <ShadcnTabsList variant="line">
          <ShadcnTabsTrigger value="overview">Overview</ShadcnTabsTrigger>
          <ShadcnTabsTrigger value="diff" disabled={view.vaultLocked}>
            Diff
          </ShadcnTabsTrigger>
        </ShadcnTabsList>
        <ShadcnTabsContent value="overview" className="flex min-h-0 flex-col gap-md overflow-auto pt-md">
          {node.state === "unknown" ? (
            <div className="flex flex-col gap-sm" data-part="recovery">
              <Banner
                kind="warning"
                message={
                  view.vaultLocked
                    ? "The vault is locked. Unlock it to see the diff and choose what happens next."
                    : "The host lost track of this agent's outcome. Choose what happens next."
                }
              />
              <span className="flex gap-xs">
                {RECOVERY.map((r) => (
                  <Button key={r.id} size="xs" busy={recover.isPending} disabled={view.vaultLocked} onClick={() => void decide(r.id)}>
                    {r.label}
                  </Button>
                ))}
              </span>
            </div>
          ) : null}
          {error ? <Banner kind="danger" message={error} /> : null}
          <Field name="Goal" value={node.goal || (view.vaultLocked ? "Sealed while the vault is locked." : "No goal recorded.")} />
          <div className="grid shrink-0 grid-cols-2 gap-sm">
            <Stat name="Time" value={formatElapsed(node.elapsedMs)} />
            <Stat name="Attempt" value={String(node.attempt)} />
            {usage ? (
              <>
                <Stat name="Tokens" value={formatTokens(usage.inputTokens + usage.outputTokens)} />
                <Stat name="Cost" value={formatCost(usage.costMinor, usage.currency)} />
              </>
            ) : null}
          </div>
          {node.writeScope.length > 0 ? <WriteScopeChips paths={node.writeScope} stacked /> : <Field name="Write scope" value="None" />}
          <Field name="Depends on" value={node.dependsOn.length > 0 ? node.dependsOn.join(", ") : "None"} />
          {node.accountId ? <Field name="Account" value={node.accountId} /> : null}
          {node.failureCode ? <Field name="Failure" value={failureCodeText(node.failureCode)} /> : null}
          {node.tools.length > 0 ? (
            <div className="flex shrink-0 flex-col gap-xxs" data-part="agent-tools">
              <span className="text-caption uppercase text-fg-subtle">Tools</span>
              {node.tools.slice(0, 8).map((t) => (
                <span key={`${t.kind}:${t.name}`} className="flex items-center justify-between text-small text-fg">
                  <span className="truncate">{t.name}</span>
                  <span className="text-fg-muted">{t.calls}</span>
                </span>
              ))}
              {node.tools.length > 8 ? <span className="text-caption text-fg-muted">{`${node.tools.length - 8} more`}</span> : null}
            </div>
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
      {node.sessionId ? (
        <SheetFooter>
          <Button size="sm" variant="secondary" className="flex-1" onClick={() => onOpenTranscript(node.sessionId)}>
            Open in new slot
          </Button>
        </SheetFooter>
      ) : null}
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
    </div>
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
    <div className="flex flex-col gap-xxs rounded-lg bg-fill-soft p-sm">
      <span className="text-caption uppercase text-fg-subtle">{name}</span>
      <span className="text-title text-fg">{value}</span>
    </div>
  );
}
