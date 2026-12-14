import { AlertCircle, ArrowLeft, Bot, CheckCircle2, ChevronRight, MinusCircle } from "lucide-react";
import { useCallback, useMemo, useRef } from "react";
import { Button, cn, EmptyState, ScrollArea, SlotContainer, Spinner, Trace } from "../../../kit";
import { displayView, type TranscriptItemVM, useStopSessionTask, useTranscript, useVendorProbes, useVendorSessions } from "../../data";
import { MarkdownView } from "../../markdown";
import { type SlotProps, useSlotActions, useSlotChrome } from "../../slot";
import { canStopRun, SubagentHeaderStatus } from "./SubagentHeaderStatus";
import { RunNowBar } from "./SubagentNowBar";
import { SubagentTranscriptView } from "./SubagentTranscriptView";
import { SubagentViewSwitch, useRunViews } from "./SubagentViewSwitch";
import { jumpToRunningStep } from "./subagentJump";
import { FileRefsProvider } from "./transcript/FileRefsProvider";
import { LiveDots } from "./transcript/rows/LiveDots";
import { AssistantRow } from "./transcript/rows/MessageRows";
import { WorkRow } from "./transcript/rows/WorkRow";
import { SessionContext, useOptionalSessionContext } from "./transcript/SessionContext";
import type { SubagentPhase } from "./transcript/subagentModel";
import { extractSubagentRuns, type SubagentRun } from "./transcript/subagentSlotModel";

function PhaseIcon({ phase }: { readonly phase: SubagentPhase }) {
  if (phase === "running" || phase === "background") {
    return <Spinner size="xs" label={phase === "background" ? "Running in background" : "Running"} />;
  }
  if (phase === "finished") {
    return <CheckCircle2 className="size-[var(--icon-sm)] shrink-0 text-status-success" strokeWidth={1.75} aria-hidden />;
  }
  if (phase === "failed") {
    return <AlertCircle className="size-[var(--icon-sm)] shrink-0 text-status-danger" strokeWidth={1.75} aria-hidden />;
  }
  return <MinusCircle className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.75} aria-hidden />;
}

type SubagentTranscriptSegment =
  | { readonly type: "message"; readonly key: string; readonly item: TranscriptItemVM }
  | { readonly type: "trace"; readonly key: string; readonly items: readonly TranscriptItemVM[] };

function buildSubagentSegments(children: readonly TranscriptItemVM[]): readonly SubagentTranscriptSegment[] {
  const segments: SubagentTranscriptSegment[] = [];
  let traceRun: TranscriptItemVM[] = [];

  const flushTrace = () => {
    const first = traceRun[0];
    if (!first) return;
    segments.push({ type: "trace", key: `trace:${first.id}`, items: traceRun });
    traceRun = [];
  };

  for (const child of children) {
    if (child.kind === "assistant_message") {
      // trim() only decides emptiness: the stored text keeps its leading indentation (code blocks).
      if (!displayView(child).text.trim()) continue;
      flushTrace();
      segments.push({ type: "message", key: child.id, item: child });
      continue;
    }
    traceRun.push(child);
  }
  flushTrace();
  return segments;
}

/** The selected run's transcript: child messages, grouped steps, and the final report when it adds something. */
function SubagentTranscript({ run }: { readonly run: SubagentRun }) {
  const session = useOptionalSessionContext();
  const scope = session ? { workspaceId: session.workspaceId, rootName: session.rootName } : undefined;
  const segments = useMemo(() => buildSubagentSegments(run.children), [run.children]);
  const lastMsg = [...segments].reverse().find((s) => s.type === "message");
  const lastText = lastMsg?.type === "message" ? displayView(lastMsg.item).text.trim() : undefined;
  const showOutput = run.output.trim() !== "" && (lastText === undefined || lastText !== run.output.trim());
  const active = run.phase === "running" || run.phase === "background";
  return (
    <>
      {segments.map((seg) =>
        seg.type === "trace" ? (
          <Trace key={seg.key} data-part="subagent-steps" className="rounded-xl border border-border-subtle bg-surface-base p-md">
            <div className="flex flex-col gap-xs">
              {seg.items.map((child) => (
                <WorkRow key={child.id} item={child} subagent />
              ))}
            </div>
          </Trace>
        ) : (
          <div key={seg.key} data-part="subagent-message" className="rounded-xl border border-border-subtle bg-surface-base p-md">
            <AssistantRow item={seg.item} />
          </div>
        ),
      )}

      {showOutput ? (
        <div data-part="subagent-output" className="rounded-xl border border-border-subtle bg-surface-base p-md">
          {segments.length > 0 ? <div className="mb-xs text-caption font-medium text-fg-muted">Final report</div> : null}
          <MarkdownView text={run.output} trust="trusted" localImageScope={scope} />
        </div>
      ) : null}

      {active && run.runningSteps.length === 0 && (segments.length > 0 || showOutput) ? <LiveDots /> : null}

      {segments.length === 0 && !showOutput ? (
        <EmptyState
          icon={<Bot className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />}
          title={active ? "Subagent is running" : "No transcript steps recorded"}
          description={
            active
              ? "Nested tool calls and output will appear here as the vendor reports them."
              : "This vendor did not report nested steps or text output for this subagent."
          }
        />
      ) : null}
    </>
  );
}

/** Master-detail slot listing all subagent runs of a session and drilling into each subagent's transcript. */
export function SubagentsSlot({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const sessionId = pane.sessionId ?? "";
  const transcript = useTranscript(sessionId);
  const stopTask = useStopSessionTask(sessionId);
  const { data: sessions = [] } = useVendorSessions();
  const { data: probes = [] } = useVendorProbes();
  const session = sessions.find((s) => s.sessionId === sessionId);
  const capability = probes.find((p) => p.vendor === session?.vendor)?.capability;

  const runs = useMemo(() => extractSubagentRuns(transcript.items), [transcript.items]);
  const selectedRun = useMemo(() => (pane.itemId ? runs.find((r) => r.id === pane.itemId) : undefined), [pane.itemId, runs]);

  const openInbox = useCallback(() => actions.openInNewSlot({ kind: "inbox", title: "Approvals Inbox" }), [actions]);
  const sessionContext = useMemo(
    () => ({
      sessionId,
      vendor: session?.vendor ?? "",
      workspaceId: session?.workspaceId ?? "",
      rootName: session?.rootName ?? "",
      openInbox,
      liveTokens: null,
      subagentActivity: null,
      backgroundTaskControl: Boolean(capability?.backgroundTaskControl),
    }),
    [sessionId, session?.vendor, session?.workspaceId, session?.rootName, openInbox, capability?.backgroundTaskControl],
  );

  // The chosen view is the slot's own, per run, for as long as the slot lives; the saved layout never holds it.
  const { viewOf, setView } = useRunViews();
  const view = viewOf(selectedRun?.id);

  const eventsRef = useRef<HTMLDivElement>(null);

  const openRun = (run: SubagentRun) => actions.openInThisSlot({ ...pane, itemId: run.id });
  const backToList = () => actions.openInThisSlot({ ...pane, itemId: undefined });

  const empty = sessionId === "" || (!transcript.isLoading && runs.length === 0);

  return (
    <SlotContainer
      chrome={chrome}
      layout="centered"
      scroll={selectedRun ? "virtual" : "auto"}
      loading={sessionId !== "" && transcript.isLoading && runs.length === 0}
      empty={empty}
      emptyProps={{
        icon: <Bot className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
        title: "No subagents yet",
        description: "Subagents spawned by this session will appear here with their progress and transcript.",
      }}
    >
      {selectedRun ? (
        <div data-part="subagent-transcript" className="flex min-h-0 min-w-0 flex-1 flex-col">
          {/* The header keeps the same gutter as the scrolling content below it, so both line up. */}
          <div className="mx-auto w-full max-w-[760px] shrink-0 overflow-y-hidden px-4 pt-4 [scrollbar-gutter:stable]">
            <div className="flex items-center justify-between gap-sm border-b border-border-subtle pb-sm">
              <div className="flex min-w-0 flex-1 items-center gap-xs">
                <Button
                  size="xs"
                  variant="ghost"
                  data-part="subagent-back-button"
                  icon={<ArrowLeft className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />}
                  onClick={backToList}
                  className="shrink-0"
                >
                  Subagents
                </Button>
                <span aria-hidden className="shrink-0 text-fg-subtle">
                  /
                </span>
                <h3 className="m-0 min-w-0 truncate text-label text-fg">{selectedRun.title}</h3>
              </div>
              <div className="flex shrink-0 items-center gap-sm">
                <SubagentViewSwitch value={view} onChange={(next) => setView(selectedRun.id, next)} />
                <SubagentHeaderStatus
                  phase={selectedRun.phase}
                  canStop={canStopRun(selectedRun.phase, selectedRun.taskId, Boolean(capability?.backgroundTaskControl))}
                  stopping={stopTask.isPending}
                  onStop={() => stopTask.mutate(selectedRun.taskId)}
                />
              </div>
            </div>
          </div>

          <RunNowBar run={selectedRun} onJump={view === "events" ? () => jumpToRunningStep(eventsRef.current) : undefined} />

          <SessionContext value={sessionContext}>
            <FileRefsProvider sessionId={sessionId} workspaceId={sessionContext.workspaceId} rootName={sessionContext.rootName}>
              {view === "transcript" ? (
                <SubagentTranscriptView key={selectedRun.id} run={selectedRun} />
              ) : (
                <ScrollArea className="min-h-0 min-w-0 flex-1">
                  <div ref={eventsRef} data-part="subagent-events" className="mx-auto flex w-full min-w-0 max-w-[760px] flex-col gap-md px-4 py-4">
                    {selectedRun.prompt ? (
                      <div className="rounded-xl border border-border-subtle bg-surface-raised/60 px-md py-sm">
                        <div className="mb-xxs text-caption font-medium text-fg-muted">Prompt</div>
                        <p className="m-0 whitespace-pre-wrap text-body text-fg">{selectedRun.prompt}</p>
                      </div>
                    ) : null}
                    <SubagentTranscript run={selectedRun} />
                  </div>
                </ScrollArea>
              )}
            </FileRefsProvider>
          </SessionContext>
        </div>
      ) : (
        <div data-part="subagent-list" className="divide-y divide-border-subtle overflow-hidden rounded-xl border border-border-subtle bg-surface-base">
          {runs.map((run) => (
            <button
              key={run.id}
              type="button"
              data-part="subagent-list-row"
              onClick={() => openRun(run)}
              className="kit-focus-ring flex min-h-[48px] w-full cursor-pointer items-center gap-md px-lg py-md text-left transition-colors hover:bg-hover-wash"
            >
              <PhaseIcon phase={run.phase} />
              <div className="flex min-w-0 flex-1 flex-col gap-xxs">
                <span className="truncate text-label text-fg">{run.title}</span>
                <span className={cn("truncate text-small", run.danger ? "text-status-danger" : "text-fg-muted")}>{run.statusLine}</span>
              </div>
              <ChevronRight className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
            </button>
          ))}
        </div>
      )}
    </SlotContainer>
  );
}
