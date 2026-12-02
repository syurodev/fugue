import { useState } from "react";
import { Banner, Button, Tabs, TabsList, TabsPanel, TabsTab } from "../../../kit";
import { type TeamViewVM, usePruneWorktrees, useReopenSealedLines } from "../../data";
import { AgentDetail } from "./AgentDetail";
import { ChannelTab } from "./ChannelTab";
import { MembersTab } from "./MembersTab";
import { ReviewPane } from "./ReviewPane";
import { TreeTab } from "./TreeTab";
import { failureText, LOCKED_NOTICE } from "./teamText";

type TabId = "channel" | "tree" | "members";
type Overlay = { readonly kind: "agent"; readonly taskId: string } | { readonly kind: "review" } | null;

export interface TeamBoardProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  readonly onOpenInbox: (request: string) => void;
  readonly onOpenTranscript: (sessionId: string) => void;
}

/** The board of one team (DA-E13): Channel, Tree and Members, with the agent and the final review on top. */
export function TeamBoard({ teamId, view, onOpenInbox, onOpenTranscript }: TeamBoardProps) {
  const [tab, setTab] = useState<TabId>("channel");
  const [overlay, setOverlay] = useState<Overlay>(null);
  const [request, setRequest] = useState<{ readonly root: string; readonly nonce: number } | null>(null);
  const [notice, setNotice] = useState<{ readonly kind: "info" | "danger"; readonly text: string } | null>(null);
  const prune = usePruneWorktrees();
  useReopenSealedLines(teamId, view.vaultLocked);

  const openThread = (root: string) => {
    setOverlay(null);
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

  if (overlay?.kind === "agent") {
    return <AgentDetail teamId={teamId} view={view} taskId={overlay.taskId} onBack={() => setOverlay(null)} onOpenTranscript={onOpenTranscript} />;
  }
  if (overlay?.kind === "review") {
    return <ReviewPane teamId={teamId} view={view} onBack={() => setOverlay(null)} onOpenInbox={onOpenInbox} />;
  }
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="team-board">
      {view.vaultLocked ? <Banner kind="warning" message={LOCKED_NOTICE} /> : null}
      {notice ? <Banner kind={notice.kind} message={notice.text} /> : null}
      <Tabs value={tab} onValueChange={(v) => setTab(v as TabId)} className="min-h-0 flex-1">
        <div className="flex items-center justify-between gap-sm pr-md">
          <TabsList>
            <TabsTab value="channel">Channel</TabsTab>
            <TabsTab value="tree">Tree</TabsTab>
            <TabsTab value="members">Members</TabsTab>
          </TabsList>
          <Button size="xs" variant="ghost" busy={prune.isPending} onClick={() => void runPrune()}>
            Prune worktrees
          </Button>
        </div>
        <TabsPanel value="channel" className="flex min-h-0 flex-1 flex-col pt-0">
          <ChannelTab teamId={teamId} view={view} requestedThread={request} onOpenInbox={onOpenInbox} />
        </TabsPanel>
        <TabsPanel value="tree" className="flex min-h-0 flex-1 flex-col pt-0">
          <TreeTab view={view} onOpenAgent={(taskId) => setOverlay({ kind: "agent", taskId })} onReview={() => setOverlay({ kind: "review" })} />
        </TabsPanel>
        <TabsPanel value="members" className="flex min-h-0 flex-1 flex-col pt-0">
          <MembersTab view={view} teamId={teamId} onOpenAgent={(taskId) => setOverlay({ kind: "agent", taskId })} onOpenThread={openThread} />
        </TabsPanel>
      </Tabs>
    </div>
  );
}
