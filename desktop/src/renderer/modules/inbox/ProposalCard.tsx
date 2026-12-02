import { ExternalLink, Plus, Undo2, Users, X } from "lucide-react";
import { memo, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { ApprovalCard, Badge, Banner, Button, IconButton, Select, type SelectOption, Textarea, TextField } from "../../../kit";
import {
  type AnswerInteractionInput,
  addTask,
  buildTree,
  editsOf,
  flattenTree,
  initialDraft,
  localTaskId,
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
  type SessionSummaryVM,
  setModel,
  type TaskNodeVM,
  type TeamViewVM,
  toggleRemoved,
  useRoleCatalog,
  useTeamList,
  useTeamView,
  useVendorModelSets,
} from "../../data";
import type { CardFailureState } from "./inboxHelpers";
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
              <div className="flex flex-wrap items-center gap-sm" data-part="proposal-header">
                <span className="text-label text-fg">{title}</span>
                {agentCount !== null ? <Badge variant="status" status="info">{`${agentCount} agent${agentCount === 1 ? "" : "s"}`}</Badge> : null}
                {deadline ? <Badge>{`deadline ${deadline}`}</Badge> : null}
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
  const vendors = useMemo(() => [...new Set(view.tasks.map((t) => t.vendor))], [view.tasks]);
  const modelsByVendor = useVendorModelSets(vendors);
  const catalogRoles = useMemo(() => (catalog ? new Set(catalog.map((r) => r.name)) : null), [catalog]);

  const locked = view.vaultLocked;
  const edits = useMemo(() => editsOf(view, draft), [view, draft]);
  const warnings = useMemo(() => proposalWarnings({ view, draft, catalogRoles, modelsByVendor }), [view, draft, catalogRoles, modelsByVendor]);
  const warningsByTask = useMemo(() => {
    const map = new Map<string, ProposalWarning[]>();
    for (const w of warnings) map.set(w.taskId, [...(map.get(w.taskId) ?? []), w]);
    return map;
  }, [warnings]);
  const rows = useMemo(() => flattenTree(buildTree(view.tasks), new Set()), [view.tasks]);
  const primary = useMemo(() => primaryNodes(view, draft), [view, draft]);
  const noteProblem = noteError(note);

  const onModel = useCallback((role: string, model: string) => setDraft((d) => setModel(d, role, model)), []);
  const onToggle = useCallback((id: string) => setDraft((d) => toggleRemoved(d, id)), []);

  const decide = (choice: ProposalChoice) => {
    if (busy || submitted.current || locked) return;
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
        disabled={locked || !offers(item, approveChoice) || (edits.changed && !edits.valid)}
        onClick={() => decide(approveChoice)}
      >
        {edits.changed ? "Approve with edits" : "Approve"}
      </Button>
    </div>
  );

  return (
    <ProposalFrame
      {...props}
      agentCount={proposedAgentCount(view, draft)}
      title={view.title || "Proposed team"}
      deadline={view.budget ? formatDeadline(view.budget.maxDurationSeconds) : undefined}
      footer={footer}
    >
      {locked ? <Banner kind="warning" message="The vault is locked, so the proposal cannot be reviewed. Unlock the vault to continue." /> : null}
      {view.brief ? <p className="m-0 whitespace-pre-wrap text-body text-fg">{view.brief}</p> : null}
      <ul aria-label="Proposed agents" data-part="proposal-tree" className="m-0 flex list-none flex-col gap-sm p-0">
        {rows.map((row) => (
          <ProposalNode
            key={row.node.taskId}
            node={row.node}
            depth={row.depth}
            edited={nodeEdited(view, draft, row.node)}
            removed={draft.removed.includes(localTaskId(view.summary.teamId, row.node.taskId))}
            localId={localTaskId(view.summary.teamId, row.node.taskId)}
            primary={primary.has(row.node.taskId)}
            model={draft.models[row.node.catalogRole] ?? row.node.model}
            modelOptions={modelOptionsFor(row.node, draft, catalog, modelsByVendor.get(row.node.vendor))}
            warnings={warningsByTask.get(row.node.taskId) ?? EMPTY_WARNINGS}
            disabled={disabled}
            onModel={onModel}
            onToggle={onToggle}
          />
        ))}
      </ul>
      {draft.added.length > 0 ? (
        <ul aria-label="Added agents" className="m-0 flex list-none flex-col gap-xs p-0">
          {draft.added.map((a) => (
            <li key={a.id} className="flex items-center gap-sm">
              <Badge variant="status" status="info">
                Edited
              </Badge>
              <span className="min-w-0 flex-1 truncate text-small text-fg">{`${a.role} · ${a.goal}`}</span>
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
      <AddAgent roles={roleNames(view, catalog)} disabled={disabled} onAdd={(role, goal) => setDraft((d) => addTask(d, view, role, goal))} />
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

interface NodeProps {
  readonly node: TaskNodeVM;
  readonly depth: number;
  readonly localId: string;
  readonly edited: boolean;
  readonly removed: boolean;
  readonly primary: boolean;
  readonly model: string;
  readonly modelOptions: readonly SelectOption[];
  readonly warnings: readonly ProposalWarning[];
  readonly disabled: boolean;
  readonly onModel: (role: string, model: string) => void;
  readonly onToggle: (localId: string) => void;
}

const WARNING_LABELS: Readonly<Record<ProposalWarning["kind"], string>> = {
  new_role: "New role",
  model_unavailable: "Model unavailable",
  overlap: "Write scope overlaps",
};

/** One proposed agent. Memoised: editing another node does not draw this one again. */
const ProposalNode = memo(function ProposalNode({
  node,
  depth,
  localId,
  edited,
  removed,
  primary,
  model,
  modelOptions,
  warnings,
  disabled,
  onModel,
  onToggle,
}: NodeProps) {
  const isLead = node.hierarchyRole === "lead";
  const role = isLead ? "Lead" : node.catalogRole || node.hierarchyRole;
  return (
    <li
      data-part="proposal-node"
      data-task={localId}
      data-edited={edited ? "true" : undefined}
      className={`flex flex-col gap-xs rounded-md border border-border p-md ${edited && !removed ? "bg-tone-info-bg" : "bg-fill-soft"}`}
      style={{ marginLeft: `${Math.min(depth, 3) * 12}px` }}
    >
      <div className="flex flex-wrap items-center gap-sm">
        <span className="text-label text-fg">{role}</span>
        <span className="text-caption text-fg-muted">{node.hierarchyRole.replaceAll("_", " ")}</span>
        {edited ? (
          <Badge variant="status" status="info">
            Edited
          </Badge>
        ) : null}
        {warnings.map((w) => (
          <Badge key={`${w.kind}:${w.message}`} variant="status" status="warning" icon={undefined}>
            {WARNING_LABELS[w.kind]}
          </Badge>
        ))}
        {isLead ? null : (
          <span className="ml-auto">
            <IconButton
              size="xs"
              variant="ghost"
              label={removed ? `Undo removal of ${role}` : `Remove ${role}`}
              icon={removed ? <Undo2 className="size-[var(--icon-xs)]" strokeWidth={1.5} /> : <X className="size-[var(--icon-xs)]" strokeWidth={1.5} />}
              disabled={disabled}
              onClick={() => onToggle(localId)}
            />
          </span>
        )}
      </div>
      {removed ? (
        <span className="text-caption text-fg-muted">Will be removed</span>
      ) : (
        <>
          {node.goal ? <p className="m-0 whitespace-pre-wrap text-small text-fg">{node.goal}</p> : null}
          {node.writeScope.length > 0 ? (
            <div className="flex flex-wrap items-center gap-xs">
              <span className="text-caption text-fg-muted">Write scope</span>
              {node.writeScope.map((s) => (
                <Badge key={s} code>
                  {s}
                </Badge>
              ))}
            </div>
          ) : null}
          {node.dependsOn.length > 0 ? (
            <span className="text-caption text-fg-muted">{`Depends on: ${node.dependsOn.map((d) => d.split(".").pop()).join(", ")}`}</span>
          ) : null}
          {isLead ? null : (
            <div className="flex flex-wrap items-end gap-md">
              {primary ? (
                <div className="min-w-[10rem]">
                  <Select
                    label="Role model"
                    options={modelOptions}
                    value={model}
                    disabled={disabled}
                    onValueChange={(next) => next !== null && onModel(node.catalogRole, next)}
                  />
                </div>
              ) : (
                <span className="text-caption text-fg-muted">{`Role model: ${model || "vendor default"}`}</span>
              )}
              <span className="text-caption text-fg-muted">{node.accountId ? `Account: ${node.accountId}` : "Account: chosen by the host"}</span>
              <span className="text-caption text-fg-muted">{`${node.vendor}${model ? ` / ${model}` : ""}`}</span>
            </div>
          )}
          {warnings.map((w) => (
            <span key={`${w.kind}:${w.message}`} className="text-caption text-tone-warning-fg">
              {w.message}
            </span>
          ))}
        </>
      )}
    </li>
  );
});

function AddAgent({
  roles,
  disabled,
  onAdd,
}: {
  readonly roles: readonly string[];
  readonly disabled: boolean;
  readonly onAdd: (role: string, goal: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [role, setRole] = useState("");
  const [goal, setGoal] = useState("");
  if (roles.length === 0) return null;
  if (!open) {
    return (
      <div>
        <Button
          size="sm"
          variant="bordered"
          icon={<Plus className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
          disabled={disabled}
          onClick={() => setOpen(true)}
        >
          Add an agent
        </Button>
      </div>
    );
  }
  const ready = role !== "" && goal.trim() !== "";
  return (
    <div data-part="proposal-add" className="flex flex-col gap-sm rounded-md border border-border p-md">
      <Select
        label="Role for new task"
        placeholder="Choose a role"
        options={roles.map((r) => ({ value: r, label: r }))}
        value={role === "" ? null : role}
        disabled={disabled}
        onValueChange={(v) => setRole(v ?? "")}
      />
      <TextField label="New task goal" placeholder="Describe the task" value={goal} disabled={disabled} onValueChange={setGoal} />
      <div className="flex justify-end gap-sm">
        <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
          Cancel
        </Button>
        <Button
          size="sm"
          variant="secondary"
          disabled={disabled || !ready}
          onClick={() => {
            onAdd(role, goal);
            setRole("");
            setGoal("");
            setOpen(false);
          }}
        >
          Add task
        </Button>
      </div>
    </div>
  );
}
