import { CheckCircle2, CircleUser, KeyRound, Settings } from "lucide-react";
import { type ReactNode, useMemo, useState } from "react";
import { ApprovalCard, Badge, Checkbox, CodeBlock, PanelCard, PromptComposer, Select, Switch, ThinkingBlock, ToolCallCard, VirtualList } from "../../kit";
import type { ApprovalItem, SlotContentData, TaskItem } from "./frameData";
import type { SlotPane } from "./types";

interface TranscriptEntry {
  readonly id: string;
  readonly render: () => ReactNode;
}

export function SessionTranscriptList({ snippet }: { readonly snippet: string }) {
  const entries = useMemo<readonly TranscriptEntry[]>(
    () => [
      {
        id: "msg-user-1",
        render: () => (
          <div className="flex justify-end">
            <div className="max-w-[90%] rounded-lg bg-surface-raised px-4 py-3 text-body text-fg">
              Implement the Electron App Frame with macOS hiddenInset, Linux CSD controls, collapsible sidebar, and multi-pane SlotGrid.
            </div>
          </div>
        ),
      },
      {
        id: "thinking-1",
        render: () => (
          <ThinkingBlock title="Thought process · Mapped Gio appwin chrome tokens" durationLabel="6s" defaultOpen={false}>
            Checked ui/internal/appwin/slotshell.go and desktop/src/kit/tokens.css so AppBg, CanvasBg islands, and 4px gutters match cleanly.
          </ThinkingBlock>
        ),
      },
      {
        id: "tool-1",
        render: () => <ToolCallCard name="write_file" status="success" summary="windowManager.ts — IPC senderFrame guard" durationLabel="42ms" />,
      },
      {
        id: "assistant-1",
        render: () => (
          <div className="flex min-w-0 flex-col gap-2">
            <p className="m-0 text-body text-fg">
              Platform chrome options in <code className="font-mono text-code-small text-fg">window.ts</code> configure{" "}
              <code className="font-mono text-code-small text-fg">hiddenInset</code> on macOS and frameless CSD on Linux:
            </p>
            <CodeBlock language="ts" code={snippet} />
          </div>
        ),
      },
    ],
    [snippet],
  );

  return (
    <VirtualList
      ariaLabel="Session transcript"
      items={entries}
      getItemKey={(entry) => entry.id}
      estimateSize={() => 84}
      layout="centered"
      followBottom
      renderItem={(entry) => entry.render()}
    />
  );
}

export function SessionComposerFooter({ pane }: { readonly pane: SlotPane }) {
  const [prompt, setPrompt] = useState("");
  return (
    <PromptComposer
      value={prompt}
      onValueChange={setPrompt}
      placeholder={`Message ${pane.title}, / for commands`}
      attachments={[{ id: "att-1", label: "SlotGrid.tsx" }]}
      onSubmit={() => setPrompt("")}
    />
  );
}

export function SlotContent({ pane, content }: { readonly pane: SlotPane; readonly content: SlotContentData }) {
  switch (pane.kind) {
    case "session":
      return <SessionTranscriptList snippet={content.transcriptSnippet} />;
    case "inbox":
      return <InboxSlotBody approvals={content.approvals} />;
    case "tasks":
      return <TasksSlotBody tasks={content.tasks} />;
    case "accounts":
      return <AccountsSlotBody />;
    case "vault":
      return <VaultSlotBody />;
    case "settings":
      return <SettingsSlotBody />;
    case "empty":
      return null;
  }
}

function InboxSlotBody({ approvals }: { readonly approvals: readonly ApprovalItem[] }) {
  const [decisions, setDecisions] = useState<Record<string, "approved" | "denied">>({});
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between">
        <span className="text-small text-fg-muted">Pending tool and git approvals</span>
        <Badge variant="status" status="warning">
          {approvals.filter((a) => !decisions[a.id]).length} awaiting
        </Badge>
      </div>

      {approvals.map((item) => {
        const decision = decisions[item.id];
        if (decision) {
          return (
            <PanelCard key={item.id}>
              <div className="flex items-center justify-between gap-3">
                <div className="flex items-center gap-2">
                  <CheckCircle2 className="size-[var(--icon-sm)] text-status-success" strokeWidth={1.5} aria-hidden />
                  <span className="text-body text-fg">{item.command}</span>
                </div>
                <Badge variant="status" status={decision === "approved" ? "success" : "danger"}>
                  {decision === "approved" ? "Approved" : "Denied"}
                </Badge>
              </div>
            </PanelCard>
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
  );
}

function TasksSlotBody({ tasks }: { readonly tasks: readonly TaskItem[] }) {
  const [checkedMap, setCheckedMap] = useState<Record<string, boolean>>(() => Object.fromEntries(tasks.map((t) => [t.id, t.done])));
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between">
        <span className="text-small text-fg-muted">Gate E1 deliverables</span>
        <Badge code>
          {Object.values(checkedMap).filter(Boolean).length}/{tasks.length}
        </Badge>
      </div>
      {tasks.map((task) => {
        const done = Boolean(checkedMap[task.id]);
        return (
          <PanelCard key={task.id}>
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <Checkbox checked={done} onCheckedChange={(next) => setCheckedMap((prev) => ({ ...prev, [task.id]: next }))} label={task.title} />
              </div>
              <Badge variant="status" status={done ? "success" : task.status}>
                {done ? "Done" : task.badge}
              </Badge>
            </div>
          </PanelCard>
        );
      })}
    </div>
  );
}

function AccountsSlotBody() {
  const providers = [
    { name: "Anthropic Claude", account: "syuro@fugue.dev", status: "Active", kind: "success" as const, quota: "84% weekly remaining" },
    { name: "OpenAI Codex", account: "work-org", status: "Active", kind: "success" as const, quota: "91% window remaining" },
    { name: "Google Gemini", account: "personal", status: "Ready", kind: "info" as const, quota: "High capacity" },
  ];
  return (
    <div className="flex flex-col gap-3">
      {providers.map((p) => (
        <PanelCard key={p.name}>
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-3">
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
        </PanelCard>
      ))}
    </div>
  );
}

function VaultSlotBody() {
  return (
    <div className="flex flex-col gap-5">
      <PanelCard>
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-3">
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
      </PanelCard>

      <PanelCard title="Stored secrets (2)">
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between py-1 text-small text-fg-muted">
            <span className="font-mono text-code-small text-fg">ANTHROPIC_API_KEY</span>
            <Badge code>scoped · dev</Badge>
          </div>
          <div className="flex items-center justify-between py-1 text-small text-fg-muted">
            <span className="font-mono text-code-small text-fg">GITHUB_TOKEN</span>
            <Badge code>scoped · all</Badge>
          </div>
        </div>
      </PanelCard>
    </div>
  );
}

function SettingsSlotBody() {
  const [autoConnect, setAutoConnect] = useState(true);
  const [density, setDensity] = useState<string | null>("islands");
  return (
    <div className="flex flex-col gap-5">
      <PanelCard
        title={
          <span className="flex items-center gap-2">
            <Settings className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
            <span>Desktop shell preferences</span>
          </span>
        }
      >
        <div className="flex flex-col gap-1">
          <Switch checked={autoConnect} onCheckedChange={setAutoConnect} label="Auto-start local host daemon" />
          <p className="m-0 text-small text-fg-muted">Spawn and verify fugue-hostd automatically when the first window opens.</p>
        </div>
        <Select
          label="Window surface style"
          value={density}
          onValueChange={setDensity}
          options={[
            { value: "islands", label: "Islands (4px gutters, 12px radius)" },
            { value: "compact", label: "Compact Islands" },
          ]}
        />
      </PanelCard>
    </div>
  );
}
