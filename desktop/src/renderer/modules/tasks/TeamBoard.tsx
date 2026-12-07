import { Trash2 } from "lucide-react";
import { useState } from "react";
import { Banner, IconButton, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger, Sheet, SheetContent } from "../../../kit";
import { formatCost, formatElapsed, formatTokens, type TeamViewVM, totalTokens, usePruneWorktrees, useReopenSealedLines } from "../../data";
import { AgentInspector } from "./AgentInspector";
import { ChannelTab } from "./ChannelTab";
import { EventsTab } from "./EventsTab";
import { MembersTab } from "./MembersTab";
import { ReviewPane } from "./ReviewPane";
import { TraceTab } from "./TraceTab";
import { TreeTab } from "./TreeTab";
import { failureText, LOCKED_NOTICE } from "./teamText";
import { UsageTab } from "./UsageTab";

const DOCK_TABS = ["channel", "members", "events", "trace", "usage"] as const;
type DockTab = (typeof DOCK_TABS)[number];
const isDockTab = (value: unknown): value is DockTab => DOCK_TABS.some((t) => t === value);

export interface TeamBoardProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  readonly onOpenInbox: (request: string) => void;
  readonly onOpenTranscript: (sessionId: string) => void;
}

/** The board of one team (DA-E13): the agent tree on a canvas, the Channel, Members, Events, Trace and Tokens & cost dock under it, the picked agent's inspector in a sheet. */
export function TeamBoard({ teamId, view, onOpenInbox, onOpenTranscript }: TeamBoardProps) {
  const [tab, setTab] = useState<DockTab>("channel");
  const [agent, setAgent] = useState("");
  const [review, setReview] = useState(false);
  const [request, setRequest] = useState<{ readonly root: string; readonly nonce: number } | null>(null);
  const [notice, setNotice] = useState<{ readonly kind: "info" | "danger"; readonly text: string } | null>(null);
  const prune = usePruneWorktrees();
  useReopenSealedLines(teamId, view.vaultLocked);

  const openThread = (root: string) => {
    setTab("channel");
    setRequest((r) => ({ root, nonce: (r?.nonce ?? 0) + 1 }));
  };
  const runPrune = async () => {
    const result = await prune.run(undefined);
    setNotice(
      result.ok
        ? { kind: "info", text: `Removed ${result.value.removedWorktrees} worktrees and ${result.value.removedBranches} branches.` }
        : { kind: "danger", text: failureText(result.error) },
    );
  };

  if (review) return <ReviewPane teamId={teamId} view={view} onBack={() => setReview(false)} onOpenInbox={onOpenInbox} />;
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="team-board">
      {view.vaultLocked ? <Banner kind="warning" message={LOCKED_NOTICE} /> : null}
      {notice ? <Banner kind={notice.kind} message={notice.text} /> : null}
      <div className="flex min-h-0 flex-[5] flex-col">
        <TreeTab view={view} onOpenAgent={setAgent} onReview={() => setReview(true)} />
      </div>
      <ShadcnTabs value={tab} onValueChange={(v) => isDockTab(v) && setTab(v)} className="min-h-0 flex-[4] gap-0">
        <div className="flex flex-wrap items-center justify-between gap-sm px-md py-sm">
          {/* Deliberate: the tab strip scrolls without any bar, unlike the global slim scrollbar elsewhere. */}
          <ShadcnTabsList className="max-w-full overflow-x-auto [scrollbar-width:none]">
            <ShadcnTabsTrigger value="channel">Channel</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="members">Members</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="events">Events</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="trace">Trace</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="usage">Tokens &amp; cost</ShadcnTabsTrigger>
          </ShadcnTabsList>
          <DockSummary view={view} />
          <IconButton
            size="xs"
            variant="ghost"
            label="Prune worktrees"
            busy={prune.isPending}
            icon={<Trash2 className="size-[var(--icon-sm)]" strokeWidth={1.5} />}
            onClick={() => void runPrune()}
          />
        </div>
        <ShadcnTabsContent value="channel" className="flex min-h-0 flex-col">
          <ChannelTab teamId={teamId} view={view} requestedThread={request} onOpenInbox={onOpenInbox} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="members" className="flex min-h-0 flex-col">
          <MembersTab view={view} teamId={teamId} onOpenAgent={setAgent} onOpenThread={openThread} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="events" className="flex min-h-0 flex-col">
          <EventsTab teamId={teamId} view={view} onOpenAgent={setAgent} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="trace" className="flex min-h-0 flex-col">
          <TraceTab view={view} onOpenAgent={setAgent} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="usage" className="flex min-h-0 flex-col">
          <UsageTab view={view} onOpenAgent={setAgent} />
        </ShadcnTabsContent>
      </ShadcnTabs>
      <Sheet open={agent !== ""} onOpenChange={(open) => !open && setAgent("")}>
        <SheetContent>
          <AgentInspector teamId={teamId} view={view} taskId={agent} onOpenTranscript={onOpenTranscript} onSelectTask={setAgent} />
        </SheetContent>
      </Sheet>
    </div>
  );
}

/** Progress, time, tokens and cost of the whole team; each part shows only what the host reported. */
function DockSummary({ view }: { readonly view: TeamViewVM }) {
  const done = view.tasks.filter((t) => t.state === "done").length;
  const started = view.tasks.filter((t) => t.startedAtMs > 0);
  const first = started.length > 0 ? Math.min(...started.map((t) => t.startedAtMs)) : 0;
  const last = started.length > 0 ? Math.max(...started.map((t) => (t.endedAtMs > 0 ? t.endedAtMs : t.startedAtMs + t.elapsedMs))) : 0;
  const usage = view.totalUsage;
  return (
    <div className="ml-auto flex items-center gap-md text-small text-fg-muted" data-part="dock-summary">
      <span>{`${done}/${view.tasks.length}`}</span>
      {first > 0 ? <span>{formatElapsed(last - first)}</span> : null}
      {usage ? <span>{formatTokens(totalTokens(usage))}</span> : null}
      {usage && usage.currency !== "" ? <span className="text-label text-fg">{formatCost(usage.costMinor, usage.currency)}</span> : null}
    </div>
  );
}
