import { ExternalLink, Undo2, Users } from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { ApprovalCard, Badge, Banner, Button, type SelectOption, Textarea, TextField } from "../../../kit";
import {
  type AnswerInteractionInput,
  addTask,
  addTeamWorkItem,
  baseEdited,
  buildTree,
  EFFORT_LEVELS,
  editsOf,
  effectiveBase,
  effectiveTaskRepo,
  effectiveTaskWorkItem,
  effectiveTeamWorkItems,
  effortIdsForModel,
  effortIdsOf,
  flattenTree,
  initialDraft,
  localTaskId,
  memberMode,
  memberModeLine,
  nodeEdited,
  noteError,
  offers,
  type PendingInteractionVM,
  type ProposalChoice,
  type ProposalDraft,
  type ProposalWarning,
  primaryNodes,
  proposalAnswer,
  proposalWarnings,
  proposedAgentCount,
  type RoleOption,
  removeAdded,
  removeTeamWorkItem,
  repoBlockMessage,
  repoChoices,
  resolveWorkItemChip,
  restoreTeamWorkItem,
  type SessionSummaryVM,
  setBase,
  setEffort,
  setModel,
  setTaskRepo,
  setTaskWorkItem,
  type TaskNodeVM,
  type TeamViewVM,
  teamWorkItemEntries,
  teamWorkItemsEdited,
  toggleRemoved,
  useRoleCatalog,
  useTeamList,
  useTeamView,
  useVendorModelLists,
  useVendorModelSets,
  useVendorProbes,
  useWorkItems,
  type WorkItemSummaryVM,
} from "../../data";
import { AddAgent } from "./AddAgent";
import type { CardFailureState } from "./inboxHelpers";
import { ProposalBase } from "./ProposalBase";
import { ProposalNode } from "./ProposalNode";
import { ProposalWorkItemChip } from "./ProposalWorkItemChip";
import { ProposalWorkItemPicker } from "./ProposalWorkItemPicker";
import { teamFailureMessage } from "./proposalText";

export interface ProposalCardProps {
  readonly item: PendingInteractionVM;
  readonly session?: SessionSummaryVM;
  readonly selected?: boolean;
  readonly busy?: boolean;
  readonly failure?: CardFailureState;
  readonly onSelect: () => void;
  readonly onOpenSession: () => void;
  readonly onSubmit: (input: AnswerInteractionInput) => void;
}

const EMPTY_WARNINGS: readonly ProposalWarning[] = [];
const DEADLINE_LABELS: readonly (readonly [number, string])[] = [
  [86400, "d"],
  [3600, "h"],
  [60, "min"],
];

/** The deadline as the budget states it: "2 h", "90 min", or "default" when the host picks one. */
export function formatDeadline(seconds: number): string {
  if (seconds <= 0) return "default";
  for (const [unit, label] of DEADLINE_LABELS) if (seconds >= unit && seconds % unit === 0) return `${seconds / unit} ${label}`;
  return `${seconds} s`;
}

/**
 * The team proposal card (desktop-app §5.1, DA-E07): the proposed tree with
 * editable models, the budget, the warnings Fugue raises and the four
 * decisions. Everything the proposal says is untrusted text and is drawn as
 * text.
 */
export function ProposalCard(props: ProposalCardProps) {
  const { item } = props;
  const list = useTeamList();
  const summary = list.data?.find((t) => t.sessionId === item.sessionId && t.state === "proposed");
  const team = useTeamView(summary?.teamId ?? "");
  const view = team.data;
  const failure = list.error ?? team.error;
  const retry = () => {
    list.refetch();
    team.refetch();
  };

  if (view && view.summary.teamId !== "") return <ProposalEditor key={view.summary.teamId} {...props} view={view} />;
  return (
    <ProposalFrame {...props} agentCount={null}>
      {failure ? (
        <Banner kind="danger" title="Could not read the proposed team" message={teamFailureMessage(failure)} actionLabel="Retry" onAction={retry} />
      ) : list.isLoading || team.isLoading || summary ? (
        <p className="m-0 text-body text-fg-muted">Loading the proposed team…</p>
      ) : (
        <Banner kind="warning" message="The host lists no proposed team for this request yet." actionLabel="Retry" onAction={retry} />
      )}
    </ProposalFrame>
  );
}

interface FrameProps extends ProposalCardProps {
  readonly agentCount: number | null;
  readonly title?: string;
  readonly deadline?: string;
  readonly headerExtra?: React.ReactNode;
  readonly footer?: React.ReactNode;
  readonly children?: React.ReactNode;
}

function ProposalFrame({
  item,
  session,
  selected = false,
  busy = false,
  failure,
  onSelect,
  onOpenSession,
  agentCount,
  title,
  deadline,
  headerExtra,
  footer,
  children,
}: FrameProps) {
  const source = session?.model ? `${session.vendor} · ${session.model} (${item.sessionId})` : `session ${item.sessionId}`;
  return (
    <section aria-label={`Team proposal from ${source}`} data-part="inbox-proposal-row">
      <ApprovalCard
        dataPart="inbox-card"
        onActivate={onSelect}
        title="Team proposal"
        headerIcon={<Users className="size-[var(--icon-md)] shrink-0 text-status-info" strokeWidth={1.5} aria-hidden />}
        toolName={item.tool}
        kindLabel="team proposal"
        originLabel="Model output"
        envTag={item.envTag || undefined}
        subtitle={
          <span>
            {source} · request {item.requestId}
          </span>
        }
        headerAction={
          <Button size="xs" variant="ghost" icon={<ExternalLink className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />} onClick={onOpenSession}>
            Open session
          </Button>
        }
        summary={item.summary || title || "Team proposal"}
        body={
          <div data-part="proposal-body" className="flex flex-col gap-lg">
            {title ? (
              <div className="flex flex-col gap-sm" data-part="proposal-header">
                <div className="flex flex-wrap items-center gap-sm">
                  <span className="text-label text-fg">{title}</span>
                  {agentCount !== null ? <Badge variant="status" status="info">{`${agentCount} agent${agentCount === 1 ? "" : "s"}`}</Badge> : null}
                  {deadline ? <Badge>{`deadline ${deadline}`}</Badge> : null}
                </div>
                {headerExtra}
              </div>
            ) : null}
            {children}
          </div>
        }
        errorBanner={failure ? <Banner kind="danger" title="Could not submit response" message={failure.message} /> : undefined}
        footer={footer}
        selected={selected}
        busy={busy}
      />
    </section>
  );
}

interface EditorProps extends ProposalCardProps {
  readonly view: TeamViewVM;
}

function ProposalEditor(props: EditorProps) {
  const { item, view, busy = false, onSubmit } = props;
  const [draft, setDraft] = useState<ProposalDraft>(() => initialDraft(view));
  const [note, setNote] = useState("");
  const noteId = useId();
  const submitted = useRef(false);
  useEffect(() => {
    if (!busy) submitted.current = false;
  }, [busy]);

  const catalog = useRoleCatalog(view.summary.workspaceId);
  const workItemsRead = useWorkItems({ workspaceId: view.summary.workspaceId || undefined });
  const workItemsList = workItemsRead.data ?? [];
  const knownByKey = useMemo(() => {
    const map = new Map<string, WorkItemSummaryVM>();
    for (const w of workItemsList) map.set(w.key, w);
    return map;
  }, [workItemsList]);
  const vendors = useMemo(() => [...new Set(view.tasks.map((t) => t.vendor))], [view.tasks]);
  const modelsByVendor = useVendorModelSets(vendors);
  const probes = useVendorProbes();
  const modelLists = useVendorModelLists(vendors);
  const effortIdsByVendor = useMemo(() => {
    const map = new Map<string, readonly string[]>();
    for (const p of probes.data ?? []) if (p.outcome === "ok") map.set(p.vendor, effortIdsOf(p.capability));
    return map;
  }, [probes.data]);
  // The levels one model offers: the listing's own when it named them, else the vendor's (FUG-222). A vendor whose probe has not answered is unknown.
  const effortIdsFor = useCallback(
    (vendor: string, model: string): readonly string[] | undefined => {
      const base = effortIdsByVendor.get(vendor);
      return base ? effortIdsForModel(base, modelLists.get(vendor), model) : undefined;
    },
    [effortIdsByVendor, modelLists],
  );
  const modesByVendor = useMemo(() => {
    const map = new Map<string, readonly string[]>();
    for (const p of probes.data ?? [])
      if (p.outcome === "ok")
        map.set(
          p.vendor,
          p.capability.permissionModeOptions.map((o) => o.id),
        );
    return map;
  }, [probes.data]);
  // The mode a member will run in, worded for its card; a role of unknown permission says nothing.
  const modeLineFor = (node: TaskNodeVM): string =>
    node.permission === ""
      ? ""
      : memberModeLine(
          memberMode({
            permission: node.permission,
            leadApproval: view.leadApprovalMode,
            leadPermission: view.leadPermissionMode,
            vendorModes: modesByVendor.get(node.vendor) ?? [],
          }),
        );
  const catalogRoles = useMemo(() => (catalog ? new Set(catalog.map((r) => r.name)) : null), [catalog]);

  const locked = view.vaultLocked;
  const edits = useMemo(() => editsOf(view, draft), [view, draft]);
  const warnings = useMemo(
    () => proposalWarnings({ view, draft, catalogRoles, modelsByVendor, effortIdsFor }),
    [view, draft, catalogRoles, modelsByVendor, effortIdsFor],
  );
  const warningsFor = useStablePerTask<ProposalWarning>();
  const optionsFor = useStablePerTask<SelectOption>();
  const warningsByTask = useMemo(() => {
    const grouped = new Map<string, ProposalWarning[]>();
    for (const w of warnings) grouped.set(w.taskId, [...(grouped.get(w.taskId) ?? []), w]);
    return grouped;
  }, [warnings]);
  const rows = useMemo(() => flattenTree(buildTree(view.tasks), new Set()), [view.tasks]);
  const primary = useMemo(() => primaryNodes(view, draft), [view, draft]);
  const noteProblem = noteError(note);
  const teamWorkItemKeys = useMemo(() => effectiveTeamWorkItems(view, draft), [view, draft]);
  const teamWorkItemSet = useMemo(() => new Set(teamWorkItemKeys), [teamWorkItemKeys]);
  const teamWorkItemsChanged = useMemo(() => teamWorkItemsEdited(view, draft), [view, draft]);
  const teamWorkItemList = useMemo(
    () => teamWorkItemEntries(view, draft).map((entry) => ({ ...entry, chip: resolveWorkItemChip(entry.key, view, knownByKey) })),
    [view, draft, knownByKey],
  );

  const roleVendor = useMemo(() => new Map(view.tasks.map((t) => [t.catalogRole, t.vendor] as const)), [view.tasks]);
  const onModel = useCallback(
    (role: string, model: string) => setDraft((d) => setModel(d, role, model, effortIdsFor(roleVendor.get(role) ?? "", model) ?? null)),
    [effortIdsFor, roleVendor],
  );
  const onEffort = useCallback((role: string, effort: string) => setDraft((d) => setEffort(d, role, effort)), []);
  const onToggle = useCallback((id: string) => setDraft((d) => toggleRemoved(d, id)), []);
  const onWorkItem = useCallback((id: string, key: string) => setDraft((d) => setTaskWorkItem(view, d, id, key)), [view]);
  const onRepo = useCallback((id: string, repo: string) => setDraft((d) => setTaskRepo(view, d, id, repo)), [view]);
  // Under a root that is not a repository every agent needs a repository; the card says so instead of leaving the host to refuse (FUG-220).
  const repoBlock = useMemo(() => repoBlockMessage(view, draft), [view, draft]);

  const decide = (choice: ProposalChoice) => {
    if (busy || submitted.current || locked || !edits.valid || repoBlock !== "") return;
    const input = proposalAnswer(item, choice, note, choice === "approve_edited" ? edits : null);
    if (!input) return;
    submitted.current = true;
    onSubmit(input);
  };

  const approveChoice: ProposalChoice = edits.changed ? "approve_edited" : "approve";
  const disabled = busy || locked;
  const footer = (
    <div data-part="inbox-actions" className="flex flex-wrap items-center justify-end gap-sm pt-xxs">
      <Button size="sm" variant="ghost" disabled={disabled || !offers(item, "reject") || Boolean(noteProblem)} onClick={() => decide("reject")}>
        Reject
      </Button>
      <Button size="sm" variant="secondary" disabled={disabled || !offers(item, "solo") || Boolean(noteProblem)} onClick={() => decide("solo")}>
        Work alone
      </Button>
      <Button
        size="sm"
        variant="primary"
        busy={busy}
        disabled={locked || !offers(item, approveChoice) || !edits.valid || repoBlock !== ""}
        onClick={() => decide(approveChoice)}
      >
        {edits.changed ? "Approve with edits" : "Approve"}
      </Button>
    </div>
  );

  const headerExtra = (
    <div data-part="proposal-work-items" className="flex flex-wrap items-center gap-xs">
      {teamWorkItemsChanged ? (
        <Badge variant="status" status="info">
          Edited
        </Badge>
      ) : null}
      {teamWorkItemList.map(({ chip, removed }) => (
        <ProposalWorkItemChip
          key={chip.key}
          chip={chip}
          disabled={disabled}
          removed={removed}
          onRemove={removed ? undefined : () => setDraft((d) => removeTeamWorkItem(view, d, chip.key))}
          onUndo={removed ? () => setDraft((d) => restoreTeamWorkItem(view, d, chip.key)) : undefined}
        />
      ))}
      <ProposalWorkItemPicker
        workspaceId={view.summary.workspaceId}
        items={workItemsList}
        excludeKeys={teamWorkItemSet}
        mode="add"
        label="Add work item"
        disabled={disabled}
        testId="team-add-work-item"
        onSelectKey={(key) => setDraft((d) => addTeamWorkItem(view, d, key))}
      />
    </div>
  );

  return (
    <ProposalFrame
      {...props}
      agentCount={proposedAgentCount(view, draft)}
      title={view.title || "Proposed team"}
      deadline={view.budget ? formatDeadline(view.budget.maxDurationSeconds) : undefined}
      headerExtra={headerExtra}
      footer={footer}
    >
      {locked ? <Banner kind="warning" message="The vault is locked, so the proposal cannot be reviewed. Unlock the vault to continue." /> : null}
      {view.brief ? <p className="m-0 whitespace-pre-wrap text-body text-fg">{view.brief}</p> : null}
      <ProposalBase
        base={effectiveBase(view, draft)}
        edited={baseEdited(view, draft)}
        leadBranch={view.leadBranch}
        branches={view.baseBranches}
        contextFiles={view.contextFiles}
        disabled={disabled}
        onBase={(next) => setDraft((d) => setBase(d, next))}
      />
      <ul aria-label="Proposed agents" data-part="proposal-tree" className="m-0 flex list-none flex-col gap-sm p-0">
        {rows.map((row) => {
          const localId = localTaskId(view.summary.teamId, row.node.taskId);
          const taskKey = effectiveTaskWorkItem(view, draft, localId);
          return (
            <ProposalNode
              key={row.node.taskId}
              node={row.node}
              depth={row.depth}
              edited={nodeEdited(view, draft, row.node)}
              removed={draft.removed.includes(localId)}
              localId={localId}
              primary={primary.has(row.node.taskId)}
              model={draft.models[row.node.catalogRole] ?? row.node.model}
              modelOptions={optionsFor(row.node.taskId, modelOptionsFor(row.node, draft, catalog, modelsByVendor.get(row.node.vendor)), (o) => o.value)}
              effort={draft.efforts[row.node.catalogRole] ?? row.node.effort}
              effortOptions={optionsFor(
                `${row.node.taskId}#effort`,
                effortOptionsFor(effortIdsFor(row.node.vendor, (draft.models[row.node.catalogRole] ?? row.node.model).trim())),
                (o) => o.value,
              )}
              effortNote={draft.effortNotes[row.node.catalogRole] ?? ""}
              modeLine={modeLineFor(row.node)}
              warnings={warningsFor(row.node.taskId, warningsByTask.get(row.node.taskId) ?? EMPTY_WARNINGS, (w) => `${w.kind}:${w.message}`)}
              workItemChip={taskKey ? resolveWorkItemChip(taskKey, view, knownByKey) : null}
              repo={effectiveTaskRepo(view, draft, localId)}
              repoChoices={view.repoRequired ? repoChoices(view, row.node.repo) : null}
              workspaceId={view.summary.workspaceId}
              workItems={workItemsList}
              disabled={disabled}
              onModel={onModel}
              onEffort={onEffort}
              onToggle={onToggle}
              onWorkItem={onWorkItem}
              onRepo={onRepo}
            />
          );
        })}
      </ul>
      {draft.added.length > 0 ? (
        <ul aria-label="Added agents" className="m-0 flex list-none flex-col gap-xs p-0">
          {draft.added.map((a) => (
            <li key={a.id} className="flex items-center gap-sm">
              <Badge variant="status" status="info">
                Edited
              </Badge>
              <span className="min-w-0 flex-1 truncate text-small text-fg">{`${a.role} · ${a.goal}`}</span>
              {a.repo !== "" ? <Badge code>{a.repo}</Badge> : null}
              <Button
                size="xs"
                variant="ghost"
                icon={<Undo2 className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
                disabled={disabled}
                onClick={() => setDraft((d) => removeAdded(d, a.id))}
              >
                Undo addition
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
      <AddAgent
        roles={roleNames(view, catalog)}
        repos={view.repoRequired ? view.repos : null}
        disabled={disabled}
        onAdd={(role, goal, repo) => setDraft((d) => addTask(d, view, role, goal, repo))}
      />
      {repoBlock !== "" ? (
        <div data-part="proposal-repo-block">
          <Banner kind="warning" message={repoBlock} />
        </div>
      ) : null}
      <fieldset className="m-0 flex min-w-0 flex-col gap-sm rounded-md border border-border p-md" data-part="proposal-budget">
        <legend className="px-xs text-label text-fg">Team budget</legend>
        <div className="grid grid-cols-2 gap-md">
          <TextField
            label="Max agents"
            placeholder="Default"
            value={draft.maxAgents}
            disabled={disabled}
            onValueChange={(v) => setDraft((d) => ({ ...d, maxAgents: v }))}
          />
          <TextField
            label="Deadline (sec.)"
            placeholder="Default"
            value={draft.deadlineSeconds}
            disabled={disabled}
            onValueChange={(v) => setDraft((d) => ({ ...d, deadlineSeconds: v }))}
          />
        </div>
        {edits.problem ? <p className="m-0 text-small text-status-danger">{edits.problem}</p> : null}
      </fieldset>
      {item.body ? (
        <div data-part="proposal-observations" className="flex flex-col gap-xxs rounded-md bg-fill-soft p-md">
          <span className="text-label text-fg">Usage & warnings</span>
          <p className="m-0 whitespace-pre-wrap text-small text-fg-muted">{item.body}</p>
        </div>
      ) : null}
      <div className="flex flex-col gap-xs">
        <label htmlFor={noteId} className="text-label text-fg">
          Note (optional)
        </label>
        <Textarea
          id={noteId}
          placeholder="For Work alone or Reject"
          value={note}
          rows={1}
          disabled={disabled}
          aria-invalid={noteProblem ? true : undefined}
          onChange={(event) => setNote(event.target.value)}
          className="min-h-0 bg-fill-soft px-lg py-md text-body"
        />
        {noteProblem ? <p className="m-0 text-small text-status-danger">{noteProblem}</p> : null}
      </div>
    </ProposalFrame>
  );
}

function roleNames(view: TeamViewVM, catalog: readonly RoleOption[] | undefined): readonly string[] {
  const names = new Set<string>(catalog?.map((r) => r.name) ?? []);
  for (const t of view.tasks) if (t.catalogRole !== "") names.add(t.catalogRole);
  return [...names];
}

/** The models a role's selector offers: the vendor's own list when known, the catalog's and the proposal's models, and the current choice. */
function modelOptionsFor(
  node: TaskNodeVM,
  draft: ProposalDraft,
  catalog: readonly RoleOption[] | undefined,
  listed: ReadonlySet<string> | undefined,
): readonly SelectOption[] {
  const ids = new Set<string>();
  for (const m of listed ?? []) ids.add(m);
  for (const r of catalog ?? []) if (r.vendor === node.vendor && r.model !== "") ids.add(r.model);
  if (node.model !== "") ids.add(node.model);
  const current = (draft.models[node.catalogRole] ?? "").trim();
  if (current !== "") ids.add(current);
  return [...ids].map((id) => ({ value: id, label: id }));
}

/** The levels a role's selector offers: the vendor's own, none when it has no effort; Auto always, since a role that had an effort can go back to the vendor default. */
function effortOptionsFor(ids: readonly string[] | undefined): readonly SelectOption[] {
  if (!ids || ids.length === 0) return [];
  return EFFORT_LEVELS.filter((e) => e.id === "" || ids.includes(e.id)).map((e) => ({ value: e.id, label: e.label }));
}

/**
 * Keeps the array a memoised row receives the same object while its content is
 * unchanged, so editing one node does not draw the others again.
 */
function useStablePerTask<T>(): (taskId: string, items: readonly T[], keyOf: (item: T) => string) => readonly T[] {
  const cache = useRef(new Map<string, { readonly signature: string; readonly items: readonly T[] }>());
  return useCallback((taskId, items, keyOf) => {
    const signature = items.map(keyOf).join("\u0000");
    const held = cache.current.get(taskId);
    if (held && held.signature === signature) return held.items;
    cache.current.set(taskId, { signature, items });
    return items;
  }, []);
}
