// The work item detail (task-hub §8.1): header with key, title, status and
// read time, the New session and Open in Jira actions, and the Overview,
// Checklist, Note and Activity tabs. The list stays in the main slot.

import { Bot, Check, Circle, CircleCheck, CircleDashed, CircleDot, ExternalLink, FolderPlus, GitPullRequest, ListTodo, Plus, Trash2, X } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import {
  Badge,
  Banner,
  Button,
  cn,
  EmptyState,
  IconButton,
  Menu,
  MenuItem,
  Progress,
  Separator,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  SlotContainer,
  TextField,
} from "../../../kit";
import { openSafeHttpsUrl, useVendorSessions, useWorkItem, useWorkItemWrite, type WorkItemDetailVM, workItemFailureText } from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome, useSlotShortcut } from "../../slot";
import { StatusIcon } from "./StatusIcon";
import {
  activityRowsOf,
  type ChecklistProgress,
  formatReadAt,
  isSnapshotStale,
  jiraUrlOf,
  newSessionSeedFor,
  planProgressLabel,
  planProgressOf,
  runningAgentsOf,
  stepsAfterAdd,
  stepsAfterRemove,
  stepsAfterToggle,
} from "./workitemsModel";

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
        <div className="shrink-0 px-sm">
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

function SectionLabel({ children, count }: { readonly children: ReactNode; readonly count?: number | string }) {
  return (
    <div className="flex items-center gap-xs px-md pt-sm text-caption font-medium text-fg-subtle">
      {children}
      {count !== undefined ? <span className="kit-tabular text-fg-subtle">{count}</span> : null}
    </div>
  );
}

function OverviewTab({ item, running }: { readonly item: WorkItemDetailVM; readonly running: number }) {
  const write = useWorkItemWrite((actions2, args: { itemId: string; revision: number; roots: readonly { rootName: string; path?: string }[] }) =>
    actions2.setRoots(args.itemId, args.revision, args.roots),
  );
  const [adding, setAdding] = useState(false);
  const [rootName, setRootName] = useState("");
  const [rootPath, setRootPath] = useState("");
  const agentLinks = item.links.filter((link) => link.state === "linked" && (link.targetKind === "session" || link.targetKind === "team"));

  const addRoot = () => {
    if (rootName.trim() === "") return;
    const roots = [
      ...item.roots.map((name) => ({ rootName: name })),
      { rootName: rootName.trim(), ...(rootPath.trim() === "" ? {} : { path: rootPath.trim() }) },
    ];
    void write.write({ itemId: item.itemId, revision: item.revision, roots }).then(
      () => {
        setAdding(false);
        setRootName("");
        setRootPath("");
      },
      () => undefined,
    );
  };

  return (
    <div className="flex flex-col gap-sm overflow-y-auto pb-lg">
      <SectionLabel count={running}>Running agents</SectionLabel>
      {agentLinks.length === 0 ? (
        <p className="px-md text-small text-fg-muted">No sessions or teams are linked to this item yet.</p>
      ) : (
        <ul className="flex flex-col px-md">
          {agentLinks.map((link) => (
            <li key={link.linkId} className="flex h-[var(--row-dense-height)] items-center gap-sm text-small" data-testid="workitem-agent-link">
              <Bot className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              <span className="min-w-0 flex-1 truncate">{link.targetKind === "session" ? `Session ${link.targetRef}` : `Team ${link.targetRef}`}</span>
              {running > 0 && link.targetKind === "session" ? (
                <Badge variant="status" status="info">
                  running
                </Badge>
              ) : null}
            </li>
          ))}
        </ul>
      )}
      <Separator />
      <SectionLabel count={item.pullRequests.length}>Pull requests</SectionLabel>
      {item.pullRequests.length === 0 ? (
        <p className="px-md text-small text-fg-muted">No pull requests reference this item.</p>
      ) : (
        <ul className="flex flex-col px-md">
          {item.pullRequests.map((pr) => (
            <li key={`${pr.repo}#${pr.number}`} className="flex h-[var(--row-dense-height)] min-w-0 items-center gap-sm text-small" data-testid="workitem-pr">
              <GitPullRequest className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
              <span className="min-w-0 truncate font-mono text-code-small text-fg-muted">{pr.repo}</span>
              <span className="kit-tabular shrink-0 font-mono text-code-small">#{pr.number}</span>
              {pr.title !== "" ? <span className="min-w-0 flex-1 truncate text-fg-muted">{pr.title}</span> : <span className="flex-1" />}
              {pr.reviewDecision !== "" ? <Badge variant="neutral">{pr.reviewDecision}</Badge> : null}
              {pr.draft ? <Badge variant="neutral">draft</Badge> : null}
              <CIBadge ci={pr.combinedCI} />
            </li>
          ))}
        </ul>
      )}
      <Separator />
      <SectionLabel count={item.roots.length}>Repositories</SectionLabel>
      <ul className="flex flex-col px-md">
        {item.roots.map((root) => (
          <li key={root} className="flex h-[var(--row-dense-height)] items-center gap-sm text-small" data-testid="workitem-root">
            <span className="font-mono text-code-small">{root}</span>
          </li>
        ))}
      </ul>
      <div className="px-md">
        {adding ? (
          <div className="flex flex-col gap-xs rounded-md border border-border-subtle p-sm" data-testid="workitem-add-repo-form">
            <TextField ariaLabel="Repository name" placeholder="Repository name (workspace root)" value={rootName} onValueChange={setRootName} />
            <TextField ariaLabel="Path" placeholder="Path (only when new to the workspace)" value={rootPath} onValueChange={setRootPath} />
            <div className="flex gap-xs">
              <Button size="sm" variant="secondary" onClick={addRoot} disabled={rootName.trim() === ""}>
                Add
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setAdding(false)}>
                Cancel
              </Button>
            </div>
          </div>
        ) : (
          <Button
            size="sm"
            variant="ghost"
            icon={<FolderPlus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={() => setAdding(true)}
            data-testid="workitem-add-repo"
          >
            Add repo
          </Button>
        )}
        {write.error ? <Banner kind="danger" message={workItemFailureText(write.error) ?? "The change was refused."} /> : null}
      </div>
    </div>
  );
}

export function CIBadge({ ci }: { readonly ci: WorkItemDetailVM["pullRequests"][number]["combinedCI"] }) {
  const LABELS = { none: "no checks", success: "CI passing", pending: "CI running", failure: "CI failing" } as const;
  return (
    <Badge variant={ci === "none" ? "neutral" : "status"} status={ci === "failure" ? "danger" : ci === "pending" ? "warning" : "success"}>
      {LABELS[ci]}
    </Badge>
  );
}

function ChecklistTab({ item }: { readonly item: WorkItemDetailVM }) {
  const write = useWorkItemWrite(
    (actions2, args: { itemId: string; revision: number; steps: readonly { stepId?: string; done?: boolean; content?: string }[] }) =>
      actions2.updateSteps(args.itemId, args.revision, args.steps),
  );
  const [draft, setDraft] = useState("");
  const addStep = () => {
    if (draft.trim() === "") return;
    void write.write({ itemId: item.itemId, revision: item.revision, steps: stepsAfterAdd(item.steps, draft.trim()) }).then(
      () => setDraft(""),
      () => undefined,
    );
  };
  const progress: ChecklistProgress = { done: item.steps.filter((step) => step.done).length, total: item.steps.length };
  return (
    <div className="flex flex-col gap-sm overflow-y-auto pb-lg">
      <SectionLabel count={`${progress.done}/${progress.total}`}>Your checklist</SectionLabel>
      {item.vaultLocked ? <Banner kind="warning" message="The vault is locked, so the checklist is hidden." /> : null}
      <ul className="flex flex-col px-md" data-testid="workitem-checklist">
        {item.steps.map((step) => (
          <li key={step.stepId} className="group flex h-[var(--row-dense-height)] items-center gap-sm text-small">
            <button
              type="button"
              aria-label={step.done ? `Mark ${step.content} not done` : `Mark ${step.content} done`}
              aria-pressed={step.done}
              onClick={() =>
                void write
                  .write({ itemId: item.itemId, revision: item.revision, steps: stepsAfterToggle(item.steps, step.stepId, !step.done) })
                  .catch(() => undefined)
              }
              className={cn("kit-focus-ring rounded-full", step.done ? "text-status-success" : "text-fg-subtle")}
            >
              {step.done ? (
                <Check className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
              ) : (
                <Circle className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
              )}
            </button>
            <span className={cn("min-w-0 flex-1 truncate", step.done && "text-fg-subtle line-through")}>{step.content}</span>
            <IconButton
              size="xs"
              variant="ghost"
              label={`Remove ${step.content}`}
              className="opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
              onClick={() =>
                void write.write({ itemId: item.itemId, revision: item.revision, steps: stepsAfterRemove(item.steps, step.stepId) }).catch(() => undefined)
              }
              icon={<Trash2 className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
            />
          </li>
        ))}
      </ul>
      <div className="px-md">
        <TextField
          ariaLabel="Add a checklist step"
          placeholder="Add a step and press Enter"
          value={draft}
          onValueChange={setDraft}
          onSubmit={addStep}
          icon={<Plus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
        />
      </div>
      {write.error ? <Banner kind="danger" message={workItemFailureText(write.error) ?? "The change was refused."} /> : null}
      <Separator />
      <SectionLabel count={item.sessionPlans.length}>Agent todos</SectionLabel>
      {item.sessionPlans.length === 0 ? (
        <p className="px-md text-small text-fg-muted">No linked session has a plan yet.</p>
      ) : (
        <ul className="flex flex-col gap-sm px-md" data-testid="workitem-session-plans">
          {item.sessionPlans.map((plan) => {
            const planProgress = planProgressOf(plan.steps);
            return (
              <li key={plan.sessionId} className="flex flex-col gap-xxs rounded-md border border-border-subtle p-sm">
                <div className="flex items-center gap-sm text-caption text-fg-muted">
                  <span className="font-mono text-code-small">{plan.sessionId}</span>
                  <Progress value={planProgress.total === 0 ? 0 : planProgress.done / planProgress.total} size="sm" />
                  <span className="kit-tabular">{planProgressLabel(planProgress)}</span>
                </div>
                <ul className="flex flex-col">
                  {plan.steps.map((step) => (
                    <li key={`${plan.sessionId}:${step.text}`} className="flex items-center gap-sm text-small text-fg-muted">
                      <span className={cn("kit-tabular w-5 text-right text-caption", step.status === "completed" && "text-status-success")}>
                        {step.status === "completed" ? "✓" : "·"}
                      </span>
                      <span className="min-w-0 flex-1 truncate">{step.text}</span>
                    </li>
                  ))}
                </ul>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

function NoteTab({ item }: { readonly item: WorkItemDetailVM }) {
  const write = useWorkItemWrite((actions2, args: { itemId: string; revision: number; markdown: string }) =>
    actions2.updateNote(args.itemId, args.revision, args.markdown),
  );
  const [text, setText] = useState(item.note?.markdown ?? "");
  const saved = item.note?.markdown ?? "";
  useEffect(() => {
    setText(saved);
  }, [saved]);
  const dirty = text !== saved;
  return (
    <div className="flex flex-col gap-sm overflow-y-auto p-md pb-lg">
      {item.vaultLocked ? <Banner kind="warning" message="The vault is locked, so the note is hidden." /> : null}
      <textarea
        aria-label="Work item note"
        data-testid="workitem-note"
        value={text}
        onChange={(event) => setText(event.target.value)}
        placeholder="Write a note for this work item (markdown)"
        className="kit-focus-ring min-h-40 w-full resize-y rounded-md bg-fill-soft p-sm font-mono text-code-small text-fg placeholder:text-placeholder"
      />
      <div className="flex items-center gap-sm">
        <Button
          size="sm"
          variant="secondary"
          disabled={!dirty}
          onClick={() => void write.write({ itemId: item.itemId, revision: item.revision, markdown: text }).catch(() => undefined)}
          data-testid="workitem-note-save"
        >
          Save note
        </Button>
        {dirty ? <span className="text-caption text-fg-muted">Unsaved changes</span> : null}
        {write.error ? <Banner kind="danger" message={workItemFailureText(write.error) ?? "The change was refused."} /> : null}
      </div>
    </div>
  );
}

function ActivityTab({ item }: { readonly item: WorkItemDetailVM }) {
  const dismiss = useWorkItemWrite((actions2, args: { itemId: string; targetKind: "session" | "team" | "branch" | "pr"; targetRef: string }) =>
    actions2.dismissLink(args.itemId, args.targetKind, args.targetRef),
  );
  const rows = activityRowsOf(item.links);
  return (
    <div className="flex flex-col overflow-y-auto pb-lg" data-testid="workitem-activity">
      {rows.length === 0 ? (
        <p className="px-md py-sm text-small text-fg-muted">Nothing links to this item yet. Keys in prompts, branches and pull requests appear here.</p>
      ) : (
        <ul className="flex flex-col">
          {rows.map(({ link, sourceLabel, targetLabel }) => (
            <li key={link.linkId} className="group flex h-[var(--row-height)] items-center gap-sm px-md text-small" data-testid="workitem-activity-row">
              <span className="min-w-0 flex-1 truncate">{targetLabel}</span>
              <Badge variant="neutral">{sourceLabel}</Badge>
              <IconButton
                size="xs"
                variant="ghost"
                label={`Dismiss ${targetLabel}`}
                className="opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
                onClick={() => void dismiss.write({ itemId: item.itemId, targetKind: link.targetKind, targetRef: link.targetRef }).catch(() => undefined)}
                icon={<X className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
              />
            </li>
          ))}
        </ul>
      )}
      {dismiss.error ? <Banner kind="danger" message={workItemFailureText(dismiss.error) ?? "The change was refused."} /> : null}
    </div>
  );
}
