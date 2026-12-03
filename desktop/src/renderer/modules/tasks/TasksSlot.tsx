import { Users } from "lucide-react";
import { useState } from "react";
import { Banner, Chip, EmptyState, SlotContainer } from "../../../kit";
import { useOptionalHostData, useTeamList, useTeamView, useUnknownTasks } from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome } from "../../slot";
import { TeamBoard } from "./TeamBoard";
import { failureText } from "./teamText";
import { UnknownTaskRecoveryCard } from "./UnknownTaskRecoveryCard";

function UnknownTasksSection() {
  const { tasks } = useUnknownTasks(true);
  if (tasks.length === 0) return null;
  return (
    <div data-testid="tasks-unknown-section" className="flex flex-col gap-sm border-b border-border px-md py-sm">
      <div className="text-label text-fg">Tasks needing recovery</div>
      {tasks.map((task) => (
        <UnknownTaskRecoveryCard key={`${task.teamId}:${task.taskId}`} task={task} />
      ))}
    </div>
  );
}

/** The Tasks slot: the board of a team, picked from the host's teams (the newest by default). */
export function TasksSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const hasHost = useOptionalHostData() !== null;
  const list = useTeamList();
  const [picked, setPicked] = useState("");
  const teams = list.data ?? [];
  const teamId = teams.some((t) => t.teamId === picked) ? picked : (teams[0]?.teamId ?? "");
  const team = useTeamView(teamId);
  const errorText = list.error ? failureText(list.error) : team.error ? failureText(team.error) : null;
  const picker =
    teams.length > 1 ? (
      <div className="flex flex-wrap gap-xs border-b border-border px-md py-xs" data-part="team-picker">
        {teams.map((t, i) => (
          <Chip key={t.teamId} label={`Team ${i + 1}`} suffix={t.state} active={t.teamId === teamId} onClick={() => setPicked(t.teamId)} />
        ))}
      </div>
    ) : null;
  return (
    <SlotContainer
      chrome={chrome}
      layout="flush"
      scroll="virtual"
      loading={list.isLoading || team.isLoading}
      error={errorText}
      onRetry={list.error ? list.refetch : team.refetch}
      empty={teams.length === 0}
      emptyProps={{
        icon: <Users className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
        title: "No teams yet",
        description: "A team appears here once you approve an agent team proposal from the Inbox.",
      }}
      banner={team.data?.summary.state === "failed" ? <Banner kind="danger" message="This team has failed." /> : undefined}
    >
      {hasHost ? <UnknownTasksSection /> : null}
      {picker}
      {team.data ? (
        <TeamBoard
          key={teamId}
          teamId={teamId}
          view={team.data}
          onOpenInbox={() => actions.openInNewSlot({ kind: "inbox", title: "Inbox" })}
          onOpenTranscript={(sessionId) => actions.openInNewSlot({ kind: "session", title: `Session ${sessionId}`, sessionId })}
        />
      ) : (
        <EmptyState title="Loading the team" />
      )}
    </SlotContainer>
  );
}
