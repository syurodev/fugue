import { Trash2 } from "lucide-react";
import { useState } from "react";
import { Banner, IconButton, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger } from "../../../kit";
import { type TeamViewVM, usePruneWorktrees, useReopenSealedLines } from "../../data";
import { AgentInspector } from "./AgentInspector";
import { ChannelTab } from "./ChannelTab";
import { EventsTab } from "./EventsTab";
import { MembersTab } from "./MembersTab";
import { ReviewPane } from "./ReviewPane";
import { TreeTab } from "./TreeTab";
import { failureText, LOCKED_NOTICE } from "./teamText";

type DockTab = "channel" | "members" | "events";

export interface TeamBoardProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  readonly onOpenInbox: (request: string) => void;
  readonly onOpenTranscript: (sessionId: string) => void;
}

/** The board of one team (DA-E13): the agent tree on a canvas, the Channel, Members and Events dock under it, the picked agent's inspector over the canvas. */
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
        <TreeTab
          view={view}
          onOpenAgent={setAgent}
          onReview={() => setReview(true)}
          inspector={
            agent === "" ? null : <AgentInspector teamId={teamId} view={view} taskId={agent} onClose={() => setAgent("")} onOpenTranscript={onOpenTranscript} />
          }
        />
      </div>
      <ShadcnTabs value={tab} onValueChange={(v) => setTab(v as DockTab)} className="min-h-0 flex-[4] gap-0 border-t border-border">
        <div className="flex items-center justify-between gap-sm px-md py-sm">
          <ShadcnTabsList>
            <ShadcnTabsTrigger value="channel">Channel</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="members">Members</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="events">Events</ShadcnTabsTrigger>
          </ShadcnTabsList>
          <IconButton
            size="xs"
            variant="ghost"
            label="Prune worktrees"
            busy={prune.isPending}
            icon={<Trash2 className="size-[var(--icon-sm)]" strokeWidth={1.5} />}
            onClick={() => void runPrune()}
          />
        </div>
        <ShadcnTabsContent value="channel" className="flex min-h-0 flex-col border-t border-border">
          <ChannelTab teamId={teamId} view={view} requestedThread={request} onOpenInbox={onOpenInbox} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="members" className="flex min-h-0 flex-col border-t border-border">
          <MembersTab view={view} teamId={teamId} onOpenAgent={setAgent} onOpenThread={openThread} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="events" className="flex min-h-0 flex-col border-t border-border">
          <EventsTab teamId={teamId} view={view} onOpenAgent={setAgent} />
        </ShadcnTabsContent>
      </ShadcnTabs>
    </div>
  );
}
