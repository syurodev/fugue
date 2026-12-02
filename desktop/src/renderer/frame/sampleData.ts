import type { NewPaneInput } from "../slot";
import type { FrameData } from "./frameData";
import type { SessionItem, WorkspaceItem } from "./types";

export const SAMPLE_WORKSPACES: readonly WorkspaceItem[] = [
  {
    id: "ws-fugue",
    name: "fugue-harness",
    branch: "main",
    path: "~/Workspace/dev-kit/fugue-harness",
    env: "dev",
  },
  {
    id: "ws-desktop",
    name: "fugue-desktop-e1",
    branch: "app-frame",
    path: "~/Workspace/dev-kit/fugue-harness/desktop",
    env: "stg",
  },
  {
    id: "ws-hostd",
    name: "fugue-hostd",
    branch: "release/v0.14",
    path: "~/Workspace/dev-kit/fugue-hostd",
    env: "prod",
  },
];

export const SAMPLE_SESSIONS: readonly SessionItem[] = [
  {
    id: "sess-claude-frame",
    workspaceId: "ws-fugue",
    title: "Claude Sonnet · App Frame",
    vendor: "claude",
    model: "Claude Sonnet 4",
    status: "running",
    statusDetail: "Editing SlotGrid.tsx",
    pendingCount: 1,
    updatedAt: "Just now",
  },
  {
    id: "sess-codex-ipc",
    workspaceId: "ws-fugue",
    title: "Codex · Window IPC",
    vendor: "codex",
    model: "GPT-5",
    status: "ready",
    updatedAt: "4m ago",
  },
  {
    id: "sess-gemini-tokens",
    workspaceId: "ws-desktop",
    title: "Gemini · Dark Tokens",
    vendor: "gemini",
    model: "Gemini 2.5 Pro",
    status: "needs_approval",
    statusDetail: "git push",
    pendingCount: 1,
    updatedAt: "12m ago",
  },
  {
    id: "sess-claude-host",
    workspaceId: "ws-hostd",
    title: "Claude · Host Reconnect",
    vendor: "claude",
    model: "Claude Sonnet 4",
    status: "ready",
    updatedAt: "1h ago",
  },
];

export const SAMPLE_INITIAL_PANES: readonly NewPaneInput[] = [
  {
    kind: "session",
    title: "Claude Sonnet · App Frame",
    subtitle: "fugue-harness",
    sessionId: "sess-claude-frame",
    workspaceId: "ws-fugue",
  },
  {
    kind: "inbox",
    title: "Approvals Inbox",
    subtitle: "2 pending requests",
  },
];

export const SAMPLE_FILL_PANES: readonly NewPaneInput[] = [
  {
    kind: "session",
    title: "Claude Sonnet · App Frame",
    subtitle: "fugue-harness",
    sessionId: "sess-claude-frame",
    workspaceId: "ws-fugue",
  },
  {
    kind: "inbox",
    title: "Approvals Inbox",
    subtitle: "2 pending requests",
  },
  {
    kind: "tasks",
    title: "Workitems & Tasks",
    subtitle: "Gate E1 queue",
  },
  {
    kind: "accounts",
    title: "Accounts & Quota",
    subtitle: "3 providers",
  },
];

/** The sample frame: the placeholder content until each module shows real host data. */
export const SAMPLE_FRAME_DATA: FrameData = {
  workspaces: SAMPLE_WORKSPACES,
  sessions: SAMPLE_SESSIONS,
  initialPanes: SAMPLE_INITIAL_PANES,
  fillPanes: SAMPLE_FILL_PANES,
};
