// The work item detail (task-hub §8.1): header with key, title, status and
// read time, the New session and Open in Jira actions, and the Overview,
// Checklist, Note and Activity tabs. The list stays in the main slot.

import { CircleCheck, CircleDashed, CircleDot, ExternalLink, ListTodo, Plus } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, Button, EmptyState, Menu, MenuItem, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger, SlotContainer } from "../../../kit";
import { openSafeHttpsUrl, useVendorSessions, useWorkItem, useWorkItemWrite, type WorkItemDetailVM, workItemFailureText } from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome, useSlotShortcut } from "../../slot";
import { ActivityTab } from "./ActivityTab";
import { ChecklistTab } from "./ChecklistTab";
import { NoteTab } from "./NoteTab";
import { OverviewTab } from "./OverviewTab";
import { StatusIcon } from "./StatusIcon";
import { formatReadAt, isSnapshotStale, jiraUrlOf, newSessionSeedFor, runningAgentsOf } from "./workitemsModel";

type DetailTab = "overview" | "checklist" | "note" | "activity";

const TAB_LABELS: Readonly<Record<DetailTab, string>> = {
  overview: "Overview",
  checklist: "Checklist",
  note: "Note",
  activity: "Activity",
};

const isDetailTab = (value: string): value is DetailTab => value === "overview" || value === "checklist" || value === "note" || value === "activity";

const SNAPSHOT_SOURCE_LABELS: Readonly<Record<"oauth" | "transcript", string>> = {
  oauth: "read from Jira",
  transcript: "read by an agent",
};

export function WorkItemDetail({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const itemId = pane.itemId ?? "";
  const { data: item, isLoading, error, refetch } = useWorkItem(itemId);
  const sessions = useVendorSessions();

  const runningIds = useMemo(
    () => new Set((sessions.data ?? []).filter((session) => session.state === "running").map((session) => session.sessionId)),
    [sessions.data],
  );

  const [tab, setTab] = useState<DetailTab>("overview");
  // TH-E10: Esc closes the detail again; the list stays in the main slot.
  useSlotShortcut("escape", () => actions.close());
  const openJira = () => {
    if (!item) return;
    const url = jiraUrlOf(item);
    if (url) openSafeHttpsUrl(url);
  };
  const newSession = () => {
    if (!item) return;
    const seed = newSessionSeedFor(item);
    actions.openInNewSlot({
      kind: "session",
      title: "New session",
      workspaceId: seed.workspaceId,
      draft: { vendor: "", model: "", effort: "", rootName: "", prompt: seed.prompt },
    });
  };

  const failureText = workItemFailureText(error);
  const body =
    itemId === "" ? (
      <EmptyState
        testId="workitem-detail-empty"
        icon={<ListTodo className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />}
        title="No work item selected"
        description="Open a work item from the list to see its detail here."
      />
    ) : null;

  return (
    <SlotContainer
      chrome={chrome}
      layout="flush"
      scroll="virtual"
      loading={itemId !== "" && isLoading && !item}
      error={error && !item ? failureText : null}
      onRetry={error && !item ? refetch : undefined}
      empty={itemId === ""}
      emptyProps={
        body
          ? undefined
          : {
              icon: <ListTodo className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
              title: "No work item selected",
              description: "Open a work item from the list to see its detail here.",
              testId: "workitem-detail-empty",
            }
      }
    >
      {itemId === "" || !item ? null : (
        <DetailBody key={item.itemId} item={item} runningIds={runningIds} onNewSession={newSession} onOpenJira={openJira} tab={tab} onTab={setTab} />
      )}
    </SlotContainer>
  );
}

function DetailBody({
  item,
  runningIds,
  onNewSession,
  onOpenJira,
  tab,
  onTab,
}: {
  readonly item: WorkItemDetailVM;
  readonly runningIds: ReadonlySet<string>;
  readonly onNewSession: () => void;
  readonly onOpenJira: () => void;
  readonly tab: DetailTab;
  readonly onTab: (tab: DetailTab) => void;
}) {
  const now = Date.now();
  const stale = isSnapshotStale(item.snapshot?.fetchedAtMs, now);
  const running = runningAgentsOf(item, runningIds);

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="workitem-detail" data-item-key={item.key}>
      <div className="flex flex-col gap-xs px-md pt-sm">
        <div className="flex items-center gap-sm">
          <StatusIcon category={item.statusCategory} className="size-[var(--icon-md)]" />
          <span className="font-mono text-code-small text-fg-muted">{item.key}</span>
          {item.kind === "local" ? <LocalStatusMenu item={item} /> : <StatusBadgeText item={item} />}
          {stale ? (
            <span className="rounded-xs bg-fill-soft px-1 py-0 text-caption text-fg-muted" data-testid="workitem-detail-stale">
              stale
            </span>
          ) : null}
        </div>
        <h3 className="text-heading text-fg">{item.title === "" ? "Sealed title" : item.title}</h3>
        {item.snapshot ? (
          <div className="flex flex-wrap items-center gap-xs text-caption text-fg-muted">
            <span>
              {SNAPSHOT_SOURCE_LABELS[item.snapshot.source]} {formatReadAt(item.snapshot.fetchedAtMs, now)}
            </span>
            {item.snapshot.statusName !== "" ? <span>· status {item.snapshot.statusName}</span> : null}
            {item.snapshot.assignee !== "" ? <span>· assigned to {item.snapshot.assignee}</span> : null}
          </div>
        ) : null}
        {item.snapshot && Object.keys(item.snapshot.fields).length > 0 ? (
          <div className="flex flex-wrap gap-xs" data-testid="workitem-detail-fields">
            {Object.entries(item.snapshot.fields).map(([name, value]) => (
              <Badge key={name} variant="neutral" className="max-w-56">
                <span className="truncate">
                  {name}: {value}
                </span>
              </Badge>
            ))}
          </div>
        ) : null}
        <div className="flex items-center gap-xs py-xxs">
          <Button
            size="sm"
            variant="secondary"
            icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={onNewSession}
            data-testid="workitem-new-session"
          >
            New session
          </Button>
          {jiraUrlOf(item) ? (
            <Button
              size="sm"
              variant="ghost"
              icon={<ExternalLink className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              onClick={onOpenJira}
              data-testid="workitem-open-jira"
            >
              Open in Jira
            </Button>
          ) : null}
        </div>
      </div>
      <ShadcnTabs
        value={tab}
        onValueChange={(value) => typeof value === "string" && isDetailTab(value) && onTab(value)}
        className="flex min-h-0 flex-1 flex-col gap-0"
      >
        <div className="shrink-0 px-md pt-sm">
          <ShadcnTabsList>
            <ShadcnTabsTrigger value="overview">{TAB_LABELS.overview}</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="checklist">{TAB_LABELS.checklist}</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="note">{TAB_LABELS.note}</ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="activity">{TAB_LABELS.activity}</ShadcnTabsTrigger>
          </ShadcnTabsList>
        </div>
        <ShadcnTabsContent value="overview" className="min-h-0 flex-1 overflow-hidden pt-lg">
          <OverviewTab item={item} running={running} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="checklist" className="min-h-0 flex-1 overflow-hidden pt-lg">
          <ChecklistTab item={item} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="note" className="min-h-0 flex-1 overflow-hidden pt-lg">
          <NoteTab item={item} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="activity" className="min-h-0 flex-1 overflow-hidden pt-lg">
          <ActivityTab item={item} />
        </ShadcnTabsContent>
      </ShadcnTabs>
    </div>
  );
}

function StatusBadgeText({ item }: { readonly item: WorkItemDetailVM }) {
  const statusName = item.snapshot?.statusName ?? "";
  return (
    <span className="text-caption text-fg-muted">
      {item.statusCategory === "todo" ? "Todo" : item.statusCategory === "in_progress" ? "In Progress" : "Done"}
      {statusName !== "" ? ` · ${statusName}` : ""}
    </span>
  );
}

const LOCAL_STATUS_ICONS = { todo: CircleDashed, in_progress: CircleDot, done: CircleCheck } as const;

function LocalStatusMenu({ item }: { readonly item: WorkItemDetailVM }) {
  const write = useWorkItemWrite((actions2, args: { itemId: string; revision: number; status: "todo" | "in_progress" | "done" }) =>
    actions2.setLocalStatus(args.itemId, args.revision, args.status),
  );
  const Icon = LOCAL_STATUS_ICONS[item.statusCategory];
  return (
    <Menu
      trigger={
        <Button size="xs" variant="ghost" data-testid="workitem-local-status">
          <Icon className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
          <span className="text-caption text-fg-muted">
            {item.statusCategory === "in_progress" ? "In Progress" : item.statusCategory === "done" ? "Done" : "Todo"}
          </span>
        </Button>
      }
    >
      {(["todo", "in_progress", "done"] as const).map((status) => {
        const OptionIcon = LOCAL_STATUS_ICONS[status];
        return (
          <MenuItem
            key={status}
            onClick={() => void write.write({ itemId: item.itemId, revision: item.revision, status }).catch(() => undefined)}
            icon={<OptionIcon className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          >
            {status === "in_progress" ? "In Progress" : status === "done" ? "Done" : "Todo"}
          </MenuItem>
        );
      })}
    </Menu>
  );
}
