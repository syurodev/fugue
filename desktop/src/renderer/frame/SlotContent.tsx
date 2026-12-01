import { CheckCircle2, CircleUser, Inbox, KeyRound, ListTodo, MessageSquare, Plus, Settings, SquareDashed } from "lucide-react";
import { useState } from "react";
import { ApprovalCard, Badge, Button, Checkbox, CodeBlock, PromptComposer, ScrollArea, Select, Switch, ThinkingBlock, ToolCallCard } from "../../kit";
import { SAMPLE_APPROVALS, SAMPLE_SESSION_SNIPPET, SAMPLE_TASKS } from "./sampleData";
import type { NewPaneInput } from "./slotGridModel";
import type { SessionItem, SlotPane } from "./types";

export interface SlotContentProps {
  readonly pane: SlotPane;
  readonly sessions: readonly SessionItem[];
  readonly canClose: boolean;
  readonly onBindPane: (pane: NewPaneInput) => void;
  readonly onCloseSlot: () => void;
  readonly onNewSession: () => void;
}

export function SlotContent({ pane, sessions, canClose, onBindPane, onCloseSlot, onNewSession }: SlotContentProps) {
  switch (pane.kind) {
    case "empty":
      return <EmptySlotBody sessions={sessions} canClose={canClose} onBindPane={onBindPane} onCloseSlot={onCloseSlot} onNewSession={onNewSession} />;
    case "session":
      return <SessionSlotBody pane={pane} />;
    case "inbox":
      return <InboxSlotBody />;
    case "tasks":
      return <TasksSlotBody />;
    case "accounts":
      return <AccountsSlotBody />;
    case "vault":
      return <VaultSlotBody />;
    case "settings":
      return <SettingsSlotBody />;
  }
}

function EmptySlotBody({
  sessions,
  canClose,
  onBindPane,
  onCloseSlot,
  onNewSession,
}: {
  readonly sessions: readonly SessionItem[];
  readonly canClose: boolean;
  readonly onBindPane: (pane: NewPaneInput) => void;
  readonly onCloseSlot: () => void;
  readonly onNewSession: () => void;
}) {
  const latestSession = sessions[0];
  return (
    <div data-testid="empty-slot-state" className="flex flex-1 flex-col items-center justify-center gap-lg p-xxl text-center">
      <div className="flex size-[var(--control-lg)] items-center justify-center rounded-full bg-fill-soft text-icon-muted">
        <SquareDashed className="size-[var(--icon-lg)]" strokeWidth={1.5} aria-hidden />
      </div>
      <div className="flex max-w-[320px] flex-col gap-xs">
        <h3 className="text-title text-fg">Empty slot</h3>
        <p className="text-small text-fg-muted">Choose a session from the sidebar or open a panel in this slot.</p>
      </div>
      <div className="flex flex-wrap items-center justify-center gap-sm">
        {latestSession ? (
          <Button
            size="sm"
            variant="primary"
            icon={<MessageSquare className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={() =>
              onBindPane({
                kind: "session",
                title: latestSession.title,
                subtitle: latestSession.vendor,
                sessionId: latestSession.id,
                workspaceId: latestSession.workspaceId,
              })
            }
          >
            Open latest session
          </Button>
        ) : (
          <Button size="sm" variant="primary" icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={onNewSession}>
            New session
          </Button>
        )}
        <Button
          size="sm"
          variant="secondary"
          icon={<Inbox className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={() => onBindPane({ kind: "inbox", title: "Approvals Inbox", subtitle: "2 pending requests" })}
        >
          Approvals
        </Button>
        <Button
          size="sm"
          variant="secondary"
          icon={<ListTodo className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={() => onBindPane({ kind: "tasks", title: "Workitems & Tasks", subtitle: "Gate E1 queue" })}
        >
          Tasks
        </Button>
        {canClose ? (
          <Button size="sm" variant="ghost" onClick={onCloseSlot}>
            Close slot
          </Button>
        ) : null}
      </div>
    </div>
  );
}

function SessionSlotBody({ pane }: { readonly pane: SlotPane }) {
  const [prompt, setPrompt] = useState("");
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div className="min-h-0 min-w-0 flex-1 overflow-y-auto p-lg">
        <div className="mx-auto flex w-full min-w-0 max-w-[var(--transcript-measure)] flex-col gap-lg">
          <div className="max-w-[90%] self-end rounded-lg bg-surface-raised px-lg py-md text-body text-fg">
            Implement the Electron App Frame with macOS hiddenInset, Linux CSD controls, collapsible sidebar, and multi-pane SlotGrid.
          </div>

          <ThinkingBlock title="Thought process · Mapped Gio appwin chrome tokens" durationLabel="6s" defaultOpen={false}>
            Checked ui/internal/appwin/slotshell.go and desktop/src/kit/tokens.css so AppBg, CanvasBg islands, and 4px gutters match cleanly.
          </ThinkingBlock>

          <ToolCallCard name="write_file" status="success" summary="windowManager.ts — IPC senderFrame guard" durationLabel="42ms" />

          <div className="flex min-w-0 flex-col gap-sm">
            <p className="text-body text-fg">
              Platform chrome options in <code className="font-mono text-code-small text-fg">window.ts</code> configure{" "}
              <code className="font-mono text-code-small text-fg">hiddenInset</code> on macOS and frameless CSD on Linux:
            </p>
            <CodeBlock language="ts" code={SAMPLE_SESSION_SNIPPET} />
          </div>
        </div>
      </div>

      <div className="shrink-0 p-lg pt-xs">
        <div className="mx-auto max-w-[var(--transcript-measure)]">
          <PromptComposer
            value={prompt}
            onValueChange={setPrompt}
            placeholder={`Message ${pane.title}, / for commands`}
            attachments={[{ id: "att-1", label: "SlotGrid.tsx" }]}
            onSubmit={() => setPrompt("")}
          />
        </div>
      </div>
    </div>
  );
}

function InboxSlotBody() {
  const [decisions, setDecisions] = useState<Record<string, "approved" | "denied">>({});
  return (
    <ScrollArea className="min-h-0 flex-1" viewportClassName="p-lg">
      <div className="flex flex-col gap-md">
        <div className="flex items-center justify-between">
          <span className="text-small text-fg-muted">Pending tool and git approvals</span>
          <Badge variant="status" status="warning">
            {SAMPLE_APPROVALS.filter((a) => !decisions[a.id]).length} awaiting
          </Badge>
        </div>

        {SAMPLE_APPROVALS.map((item) => {
          const decision = decisions[item.id];
          if (decision) {
            return (
              <div key={item.id} className="flex items-center justify-between rounded-lg border border-border-subtle bg-surface-base px-lg py-md">
                <div className="flex items-center gap-sm">
                  <CheckCircle2 className="size-[var(--icon-sm)] text-status-success" strokeWidth={1.5} aria-hidden />
                  <span className="text-body text-fg">{item.command}</span>
                </div>
                <Badge variant="status" status={decision === "approved" ? "success" : "danger"}>
                  {decision === "approved" ? "Approved" : "Denied"}
                </Badge>
              </div>
            );
          }
          return (
            <ApprovalCard
              key={item.id}
              toolName={item.sessionTitle}
              summary={item.detail}
              commandPreview={item.command}
              risk={item.risk}
              onAllow={() => setDecisions((prev) => ({ ...prev, [item.id]: "approved" }))}
              onDeny={() => setDecisions((prev) => ({ ...prev, [item.id]: "denied" }))}
            />
          );
        })}
      </div>
    </ScrollArea>
  );
}

function TasksSlotBody() {
  const [checkedMap, setCheckedMap] = useState<Record<string, boolean>>(() => Object.fromEntries(SAMPLE_TASKS.map((t) => [t.id, t.done])));
  return (
    <ScrollArea className="min-h-0 flex-1" viewportClassName="p-lg">
      <div className="flex flex-col gap-sm">
        <div className="mb-xs flex items-center justify-between">
          <span className="text-small text-fg-muted">Gate E1 deliverables</span>
          <Badge code>
            {Object.values(checkedMap).filter(Boolean).length}/{SAMPLE_TASKS.length}
          </Badge>
        </div>
        {SAMPLE_TASKS.map((task) => {
          const done = Boolean(checkedMap[task.id]);
          return (
            <div key={task.id} className="flex items-center justify-between gap-md rounded-lg border border-border-subtle bg-surface-base px-lg py-md">
              <div className="flex min-w-0 items-center gap-md">
                <Checkbox checked={done} onCheckedChange={(next) => setCheckedMap((prev) => ({ ...prev, [task.id]: next }))} label={task.title} />
              </div>
              <Badge variant="status" status={done ? "success" : task.status}>
                {done ? "Done" : task.badge}
              </Badge>
            </div>
          );
        })}
      </div>
    </ScrollArea>
  );
}

function AccountsSlotBody() {
  const providers = [
    { name: "Anthropic Claude", account: "syuro@fugue.dev", status: "Active", kind: "success" as const, quota: "84% weekly remaining" },
    { name: "OpenAI Codex", account: "work-org", status: "Active", kind: "success" as const, quota: "91% window remaining" },
    { name: "Google Gemini", account: "personal", status: "Ready", kind: "info" as const, quota: "High capacity" },
  ];
  return (
    <ScrollArea className="min-h-0 flex-1" viewportClassName="p-lg">
      <div className="flex flex-col gap-md">
        {providers.map((p) => (
          <div key={p.name} className="flex items-center justify-between gap-md rounded-lg border border-border-subtle bg-surface-base p-lg">
            <div className="flex items-center gap-md">
              <CircleUser className="size-[var(--icon-lg)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              <div className="flex flex-col">
                <span className="text-label text-fg">{p.name}</span>
                <span className="text-small text-fg-muted">
                  {p.account} · {p.quota}
                </span>
              </div>
            </div>
            <Badge variant="status" status={p.kind}>
              {p.status}
            </Badge>
          </div>
        ))}
      </div>
    </ScrollArea>
  );
}

function VaultSlotBody() {
  return (
    <ScrollArea className="min-h-0 flex-1" viewportClassName="p-lg">
      <div className="flex flex-col gap-md">
        <div className="flex items-center justify-between rounded-lg border border-border-subtle bg-surface-base p-lg">
          <div className="flex items-center gap-md">
            <KeyRound className="size-[var(--icon-md)] text-status-success" strokeWidth={1.5} aria-hidden />
            <div className="flex flex-col">
              <span className="text-label text-fg">Host Vault Unlocked</span>
              <span className="text-small text-fg-muted">Scoped credentials stay in the local host daemon</span>
            </div>
          </div>
          <Badge variant="status" status="success">
            Unlocked
          </Badge>
        </div>
        <div className="flex flex-col gap-xs rounded-lg border border-border-subtle bg-surface-base p-lg">
          <span className="text-small font-medium text-fg">Stored secrets (2)</span>
          <div className="flex items-center justify-between py-xs text-small text-fg-muted">
            <span className="font-mono text-code-small text-fg">ANTHROPIC_API_KEY</span>
            <Badge code>scoped · dev</Badge>
          </div>
          <div className="flex items-center justify-between py-xs text-small text-fg-muted">
            <span className="font-mono text-code-small text-fg">GITHUB_TOKEN</span>
            <Badge code>scoped · all</Badge>
          </div>
        </div>
      </div>
    </ScrollArea>
  );
}

function SettingsSlotBody() {
  const [autoConnect, setAutoConnect] = useState(true);
  const [density, setDensity] = useState<string | null>("islands");
  return (
    <ScrollArea className="min-h-0 flex-1" viewportClassName="p-lg">
      <div className="flex flex-col gap-lg">
        <div className="flex items-center gap-sm text-small text-fg-muted">
          <Settings className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
          <span>Desktop shell preferences</span>
        </div>
        <div className="flex flex-col gap-xs">
          <Switch checked={autoConnect} onCheckedChange={setAutoConnect} label="Auto-start local host daemon" />
          <p className="m-0 text-small text-fg-muted">Spawn and verify fugue-hostd automatically when the first window opens.</p>
        </div>
        <Select
          label="Window surface style"
          value={density}
          onValueChange={setDensity}
          options={[
            { value: "islands", label: "Islands (4px gutters, 8px radius)" },
            { value: "compact", label: "Compact Islands" },
          ]}
        />
      </div>
    </ScrollArea>
  );
}
