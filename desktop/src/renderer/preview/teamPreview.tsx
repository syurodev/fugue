import { create } from "@bufbuild/protobuf";
import { createRouterTransport } from "@connectrpc/connect";
import { useEffect, useMemo } from "react";
import { AccountSchema, AccountService, ListAccountsResponseSchema, QuotaWindowSchema } from "../../gen/fugue/accounts/v1/accounts_pb";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import { AnswerResponseSchema, InteractionService, ListPendingResponseSchema, PendingRequestSchema } from "../../gen/fugue/interaction/v1/interaction_pb";
import { ListSecretsResponseSchema, SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import {
  ChannelLineSchema,
  FollowUpTaskResponseSchema,
  GetTeamResponseSchema,
  ListTeamsResponseSchema,
  PageChannelResponseSchema,
  PostChannelMessageResponseSchema,
  RestartTaskResponseSchema,
  StopTaskResponseSchema,
  TaskNodeSchema,
  TaskService,
  TeamBudgetSchema,
  TeamSummarySchema,
  TeamViewSchema,
  TeamWorkItemSchema,
  ToolSpanSchema,
  ToolUsageSchema,
  UsageMetricsSchema,
} from "../../gen/fugue/tasks/v1/tasks_pb";
import { GetStatusResponseSchema, VaultService, VaultStatusSchema } from "../../gen/fugue/vault/v1/vault_pb";
import {
  ListSessionsResponseSchema,
  ListVendorModelsResponseSchema,
  ProbeVendorsResponseSchema,
  Vendor,
  VendorService,
  VendorSessionSchema,
} from "../../gen/fugue/vendors/v1/vendors_pb";
import {
  CreateLocalWorkItemResponseSchema,
  ListWorkItemsResponseSchema,
  WorkItemKind,
  WorkItemSchema,
  WorkItemService,
  WorkItemStatusCategory,
  WorkItemSummarySchema,
} from "../../gen/fugue/workitems/v1/workitems_pb";
import type { ThemeMode } from "../../kit";
import { createHostData, HostDataProvider } from "../data";
import { AppFrame } from "../frame/AppFrame";
import type { FrameData } from "../frame/frameData";
import { SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "../frame/sampleData";
import { HostConnectionManager } from "../rpc/hostConnection";

type TeamScene =
  | "proposal"
  | "proposal-workitems"
  | "proposal-repos"
  | "proposal-repo-picker"
  | "proposal-base"
  | "proposal-scope"
  | "proposal-effort"
  | "proposal-model-effort"
  | "proposal-modes"
  | "board"
  | "followup"
  | "controls"
  | "usage";

const TEAM = "team-fugue";
const SESSION = "sess-claude-frame";
const T0 = 1_760_000_000;

// The board's clock runs from the page load, so a running agent's bar always ends at "now".
const NOW_S = Math.floor(Date.now() / 1000);
const ago = (seconds: number) => ({ seconds: BigInt(NOW_S - seconds), nanos: 0 });
const usage = (inputTokens: number, outputTokens: number, cachedTokens: number, costMinor: number) =>
  create(UsageMetricsSchema, {
    inputTokens: BigInt(inputTokens),
    outputTokens: BigInt(outputTokens),
    cachedTokens: BigInt(cachedTokens),
    costMinor: BigInt(costMinor),
    currency: "USD",
  });
const call = (name: string, startedAgo: number, durationMs: number, status = "succeeded") =>
  create(ToolSpanSchema, { name, kind: "builtin", startedAt: ago(startedAgo), durationMs: BigInt(durationMs), status });
const tools = (...entries: readonly (readonly [string, number])[]) => entries.map(([name, calls]) => create(ToolUsageSchema, { name, kind: "builtin", calls }));

declare global {
  interface Window {
    /** The usage scene's fake host: `bump()` adds usage to one agent and sends the `usage.updated` signal, as the host does. */
    __teamPreviewUsage?: { readonly bump: () => void };
  }
}

const params = () => new URLSearchParams(window.location.search);
const sceneParam = (): TeamScene => {
  const scene = params().get("scene");
  if (
    scene === "board" ||
    scene === "followup" ||
    scene === "controls" ||
    scene === "usage" ||
    scene === "proposal-workitems" ||
    scene === "proposal-repos" ||
    scene === "proposal-repo-picker" ||
    scene === "proposal-base" ||
    scene === "proposal-scope" ||
    scene === "proposal-effort" ||
    scene === "proposal-model-effort" ||
    scene === "proposal-modes"
  )
    return scene;
  return "proposal";
};
const teamStateParam = () => (params().get("state") === "final_review" ? "final_review" : "active");
const themeParam = (): ThemeMode => (params().get("theme") === "dark" ? "dark" : "light");

const node = (id: string, init: Record<string, unknown>) => create(TaskNodeSchema, { taskId: `${TEAM}.${id}`, vendor: "claude", attempt: 1, ...init });

function proposedView() {
  return create(TeamViewSchema, {
    summary: create(TeamSummarySchema, { teamId: TEAM, workspaceId: "ws-fugue", sessionId: SESSION, state: "proposed", taskCount: 4 }),
    title: "Gate E1 team board",
    brief: "Build the team board and verify it in both themes.",
    budget: create(TeamBudgetSchema, { maxAgents: 6, maxDurationSeconds: 7200n }),
    pendingRequestId: "req-prop-1",
    tasks: [
      node("lead", { hierarchyRole: "lead", catalogRole: "lead", model: "claude-opus", state: "queued", goal: "Coordinate the team" }),
      node("backend", {
        parentTaskId: `${TEAM}.lead`,
        hierarchyRole: "member",
        catalogRole: "backend",
        model: "claude-sonnet",
        state: "queued",
        goal: "Add the TaskService read model",
        writeScope: ["internal/tasks/**", "proto/**"],
      }),
      node("frontend", {
        parentTaskId: `${TEAM}.lead`,
        hierarchyRole: "member",
        catalogRole: "frontend",
        model: "claude-sonnet",
        state: "queued",
        goal: "Build the board in the desktop client",
        writeScope: ["desktop/src/**"],
        dependsOn: [`${TEAM}.backend`],
      }),
      node("reviewer", {
        parentTaskId: `${TEAM}.lead`,
        hierarchyRole: "member",
        catalogRole: "reviewer",
        model: "claude-haiku",
        state: "queued",
        goal: "Review the change against the quality gates",
        writeScope: ["desktop/src/**"],
      }),
    ],
  });
}

const REPOS: Readonly<Record<string, string>> = {
  backend: "fsap-audit-service",
  frontend: "fsap-console-web",
  reviewer: "fsap-audit-service",
};

/** A proposal under a folder of repositories (FUG-218): each task names its repository, one work item cannot be linked yet. */
function proposedReposView() {
  const base = proposedView();
  return create(TeamViewSchema, {
    ...base,
    workItems: [
      create(TeamWorkItemSchema, {
        key: "FSAP-210",
        kind: WorkItemKind.JIRA,
        statusCategory: WorkItemStatusCategory.IN_PROGRESS,
        title: "Audit trail for the policy service",
      }),
      create(TeamWorkItemSchema, { key: "FSAP-211", kind: WorkItemKind.JIRA, unresolvable: true }),
    ],
    tasks: base.tasks.map((t) =>
      create(TaskNodeSchema, {
        ...t,
        repo: REPOS[t.catalogRole] ?? "",
        workItem: t.catalogRole === "backend" ? create(TeamWorkItemSchema, { key: "FSAP-211", kind: WorkItemKind.JIRA, unresolvable: true }) : t.workItem,
      }),
    ),
  });
}

/** 54 repositories, as in a real folder of services: more than the lead's error list names, so the picker has to search. */
const PICKER_REPOS = [
  "fsap-audit-service",
  "fsap-console-web",
  "fsap-gateway-config-service",
  "fsap-policy-service",
  "fsap-upstream-auth",
  ...Array.from({ length: 49 }, (_, i) => `fsap-service-${String(i + 1).padStart(2, "0")}`),
];

/** A proposal under a folder of repositories where the frontend task names none yet (FUG-220): the card offers a picker and blocks approval until it is chosen. */
function proposedRepoPickerView() {
  const base = proposedView();
  return create(TeamViewSchema, {
    ...base,
    repoRequired: true,
    repos: PICKER_REPOS,
    tasks: base.tasks.map((t) =>
      create(TaskNodeSchema, { ...t, repo: t.catalogRole === "backend" || t.catalogRole === "reviewer" ? "fsap-audit-service" : "" }),
    ),
  });
}

/** A proposal that names its base branch and carries the lead's context files (FUG-229); the owner can pick another branch. */
function proposedBaseView() {
  return create(TeamViewSchema, {
    ...proposedView(),
    base: "feat/FSAP-6267-keep-kong-v1",
    contextFiles: ["docs/superpowers/plans/2026-12-07-gateway-sync-version-kong-v1.md", "docs/notes/kong-v1-routes.md"],
    baseBranches: ["main", "feat/FSAP-6267-keep-kong-v1", "release/2026-12"],
    leadBranch: "main",
  });
}

const SCOPE_PACKAGES = ["gateway", "policy", "routing", "upstream", "plugins"];
const SCOPE_FILES = [
  "ApiPolicyLookupService",
  "GatewayRouteSyncCoordinator",
  "UpstreamAuthCredentialResolver",
  "PluginSettingsOverrideRepository",
  "ExposurePublishingJobScheduler",
];

/** 25 Java-style paths of 90+ characters, so the write scope overflows an unguarded card (FUG-227). */
const LONG_SCOPE = Array.from(
  { length: 25 },
  (_, i) => `core/src/main/java/com/finx/fsapconfig/core/${SCOPE_PACKAGES[i % 5]}/${SCOPE_FILES[Math.floor(i / 5)]}${i % 5 === 0 ? "" : i % 5}.java`,
);

/** A proposal whose backend task writes to 25 long paths (FUG-227). */
function proposedScopeView() {
  const base = proposedView();
  return create(TeamViewSchema, {
    ...base,
    tasks: base.tasks.map((t) => create(TaskNodeSchema, { ...t, writeScope: t.catalogRole === "backend" ? LONG_SCOPE : t.writeScope })),
  });
}

const EFFORTS: Readonly<Record<string, string>> = { backend: "high", frontend: "medium" };

/** A proposal with an effort per role (FUG-219): two Claude roles carry one, the reviewer runs on a vendor with no effort levels. */
function proposedEffortView() {
  const base = proposedView();
  return create(TeamViewSchema, {
    ...base,
    tasks: base.tasks.map((t) =>
      create(TaskNodeSchema, {
        ...t,
        effort: EFFORTS[t.catalogRole] ?? "",
        vendor: t.catalogRole === "reviewer" ? "agy" : t.vendor,
        model: t.catalogRole === "reviewer" ? "gemini-3-pro" : t.model,
      }),
    ),
  });
}

/** The proposal with per-model effort levels (FUG-222): the listing gives model A `high` only and model B `high, medium`. */
const MODEL_A = "claude-opus-4-7";
const MODEL_B = "claude-sonnet-4-6";
function proposedModelEffortView() {
  const base = proposedView();
  const per: Readonly<Record<string, { model: string; effort: string }>> = {
    backend: { model: MODEL_A, effort: "high" },
    frontend: { model: MODEL_B, effort: "medium" },
  };
  return create(TeamViewSchema, {
    ...base,
    tasks: base.tasks.map((t) => create(TaskNodeSchema, { ...t, ...(per[t.catalogRole] ?? {}) })),
  });
}

const PERMISSIONS: Readonly<Record<string, string>> = { backend: "write", frontend: "write", reviewer: "read" };

/** A proposal whose lead runs in Auto (FUG-233): the two writers inherit it, the reviewer stays read-only. */
function proposedModesView() {
  const base = proposedView();
  return create(TeamViewSchema, {
    ...base,
    leadApprovalMode: "auto",
    leadPermissionMode: "auto",
    tasks: base.tasks.map((t) => create(TaskNodeSchema, { ...t, permission: PERMISSIONS[t.catalogRole] ?? "" })),
  });
}

function boardView() {
  return create(TeamViewSchema, {
    summary: create(TeamSummarySchema, {
      teamId: TEAM,
      workspaceId: "ws-fugue",
      sessionId: SESSION,
      state: "active",
      taskCount: 5,
      runningCount: 2,
      askingCount: 1,
      failedCount: 1,
    }),
    title: "Gate E1 team board",
    tasks: [
      node("lead", {
        hierarchyRole: "lead",
        catalogRole: "lead",
        model: "claude-opus",
        state: "running",
        goal: "Coordinate the team",
        elapsedMs: 754000n,
        name: "Coordinate",
        startedAt: ago(760),
        usage: usage(39500, 6500, 22100, 64),
        tools: tools(["Read", 14], ["Task", 4]),
        toolSpans: [call("Read", 750, 900), call("Task", 700, 120000), call("Read", 300, 800)],
        toolCallCount: 18,
      }),
      node("backend", {
        parentTaskId: `${TEAM}.lead`,
        hierarchyRole: "member",
        catalogRole: "backend",
        model: "claude-sonnet",
        state: "running",
        goal: "Add the TaskService read model",
        elapsedMs: 421000n,
        lastChannelSeq: 4n,
        name: "Read model",
        startedAt: ago(700),
        usage: usage(52300, 7900, 18400, 27),
        tools: tools(["Read", 22], ["Edit", 9], ["Bash", 6]),
        toolSpans: [call("Read", 690, 1200), call("Edit", 640, 2000), call("Bash", 520, 38000), call("Edit", 300, 1500)],
        toolCallCount: 37,
      }),
      node("frontend", {
        parentTaskId: `${TEAM}.lead`,
        hierarchyRole: "member",
        catalogRole: "frontend",
        model: "claude-sonnet",
        state: "asking",
        goal: "Build the board in the desktop client",
        elapsedMs: 398000n,
        lastChannelSeq: 6n,
        name: "Board UI",
        startedAt: ago(690),
        usage: usage(21800, 2100, 4000, 12),
        tools: tools(["Read", 11], ["Edit", 5]),
        toolSpans: [call("Read", 680, 1000), call("Edit", 560, 2500, "failed"), call("Read", 200, 900)],
        toolCallCount: 16,
      }),
      node("tests", {
        parentTaskId: `${TEAM}.frontend`,
        hierarchyRole: "member",
        catalogRole: "tester",
        model: "claude-haiku",
        state: "failed",
        failureCode: "tests_failed",
        goal: "Write the Playwright specs",
        elapsedMs: 96000n,
        lastChannelSeq: 5n,
        name: "Specs",
        startedAt: ago(200),
        endedAt: ago(104),
        usage: usage(41900, 2600, 0, 3),
        tools: tools(["Bash", 4]),
        toolSpans: [call("Bash", 190, 45000, "failed")],
        toolCallCount: 4,
      }),
      node("docs", {
        parentTaskId: `${TEAM}.lead`,
        hierarchyRole: "member",
        catalogRole: "writer",
        model: "claude-haiku",
        state: "done",
        goal: "Update the verification register",
        elapsedMs: 61000n,
        lastChannelSeq: 3n,
        name: "Register",
        startedAt: ago(400),
        endedAt: ago(339),
        usage: usage(33600, 5400, 9200, 5),
        tools: tools(["Edit", 3]),
        toolSpans: [call("Edit", 390, 1500)],
        toolCallCount: 3,
      }),
    ],
    totalUsage: usage(189100, 24500, 53700, 111),
  });
}

/**
 * FUG-29: the board with a team budget it is nearing (4 of 5 agents, 12 of 15 minutes), per-agent usage, a claude account near the quota gate
 * and a codex account past it. The codex agent is the one that shows the over-the-limit tint on its card.
 */
function usageView() {
  const view = boardView();
  view.budget = create(TeamBudgetSchema, { maxAgents: 5, maxDurationSeconds: 900n });
  const tests = view.tasks.find((t) => t.taskId === `${TEAM}.tests`);
  if (tests) tests.vendor = "codex";
  return view;
}

const PREVIEW_ACCOUNTS = [
  create(AccountSchema, {
    vendor: Vendor.CLAUDE,
    state: "ok",
    login: "logged_in",
    cli: "installed",
    quotaKnown: true,
    quotaGate: 0.85,
    windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 0.72, status: "allowed_warning" })],
  }),
  create(AccountSchema, {
    vendor: Vendor.CODEX,
    state: "ok",
    login: "logged_in",
    cli: "installed",
    quotaKnown: true,
    quotaGate: 0.85,
    windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 0.91, status: "allowed_warning" })],
  }),
];

const VENDOR_WIRE: Readonly<Record<number, string>> = { [Vendor.CLAUDE]: "claude", [Vendor.CODEX]: "codex" };

/** The `quota` topic's snapshot, which is where the board reads the account quota (the team read model carries none). */
const quotaSnapshot = (scene: TeamScene) =>
  new TextEncoder().encode(
    JSON.stringify({
      accounts: (scene === "usage" ? PREVIEW_ACCOUNTS : []).map((a) => ({
        vendor: VENDOR_WIRE[a.vendor] ?? "",
        state: a.state,
        login: a.login,
        quota_known: a.quotaKnown,
        quota_gate: a.quotaGate,
        windows: a.windows.map((w) => ({ name: w.name, utilization: w.utilization, resets_at: w.resetsAt, status: w.status })),
        cli: a.cli,
      })),
    }),
  );

/** Done work with two follow-ups under it: one resumed the same agent, one started a new agent. */
function followUpView() {
  const lead = `${TEAM}.lead`;
  return create(TeamViewSchema, {
    summary: create(TeamSummarySchema, {
      teamId: TEAM,
      workspaceId: "ws-fugue",
      sessionId: SESSION,
      state: teamStateParam(),
      taskCount: 5,
      runningCount: 2,
    }),
    title: "Gate E1 team board",
    tasks: [
      node("lead", {
        hierarchyRole: "lead",
        catalogRole: "lead",
        model: "claude-opus",
        state: "running",
        goal: "Coordinate the team",
        elapsedMs: 754000n,
        name: "Coordinate",
      }),
      node("docs", {
        parentTaskId: lead,
        hierarchyRole: "member",
        catalogRole: "writer",
        model: "claude-haiku",
        state: "done",
        goal: "Update the verification register",
        elapsedMs: 61000n,
        name: "Register",
        writeScope: ["docs/verification.md"],
      }),
      node("docs.f1", {
        parentTaskId: lead,
        hierarchyRole: "member",
        catalogRole: "writer",
        model: "claude-haiku",
        state: "running",
        goal: "Add the evidence row",
        elapsedMs: 12000n,
        name: "Register 2",
        followUpOf: `${TEAM}.docs`,
        followUpMode: "resumed",
        writeScope: ["docs/verification.md"],
      }),
      node("api", {
        parentTaskId: lead,
        hierarchyRole: "member",
        catalogRole: "backend",
        model: "claude-sonnet",
        state: "done",
        goal: "Add the read model",
        elapsedMs: 300000n,
        name: "Read model",
        writeScope: ["internal/tasks/**"],
      }),
      node("api.f1", {
        parentTaskId: lead,
        hierarchyRole: "member",
        catalogRole: "backend",
        model: "claude-sonnet",
        state: "running",
        goal: "Fix the paging bug",
        elapsedMs: 8000n,
        name: "Read model fix",
        followUpOf: `${TEAM}.api`,
        followUpMode: "fresh",
        followUpReason: "worktree_dirty",
        writeScope: ["internal/tasks/**"],
      }),
    ],
  });
}

/** Active work next to stopped and failed work, so the Agent Detail Stop and Restart controls have their states (FUG-28). */
function controlsView() {
  const lead = `${TEAM}.lead`;
  return create(TeamViewSchema, {
    summary: create(TeamSummarySchema, {
      teamId: TEAM,
      workspaceId: "ws-fugue",
      sessionId: SESSION,
      state: "active",
      taskCount: 5,
      runningCount: 2,
      askingCount: 0,
      failedCount: 1,
      lastSeq: 12n,
    }),
    title: "Gate E1 team board",
    tasks: [
      node("lead", {
        hierarchyRole: "lead",
        catalogRole: "lead",
        model: "claude-opus",
        state: "running",
        goal: "Coordinate the team",
        elapsedMs: 754000n,
        name: "Coordinate",
        startedAt: ago(760),
      }),
      node("backend", {
        parentTaskId: lead,
        hierarchyRole: "member",
        catalogRole: "backend",
        model: "claude-sonnet",
        state: "running",
        goal: "Add the TaskService read model",
        elapsedMs: 421000n,
        lastChannelSeq: 4n,
        name: "Read model",
        startedAt: ago(700),
        usage: usage(52300, 7900, 18400, 27),
        toolCallCount: 37,
      }),
      node("bench", {
        parentTaskId: lead,
        hierarchyRole: "member",
        catalogRole: "backend",
        model: "claude-sonnet",
        state: "stopped",
        failureCode: "stopped_by_user",
        goal: "Benchmark the tree layout",
        elapsedMs: 88000n,
        name: "Bench",
        startedAt: ago(300),
        endedAt: ago(212),
      }),
      node("specs", {
        parentTaskId: lead,
        hierarchyRole: "member",
        catalogRole: "tester",
        model: "claude-haiku",
        state: "failed",
        failureCode: "tests_failed",
        goal: "Write the Playwright specs",
        elapsedMs: 96000n,
        name: "Specs",
        startedAt: ago(200),
        endedAt: ago(104),
        usage: usage(41900, 2600, 0, 3),
      }),
      node("docs", {
        parentTaskId: lead,
        hierarchyRole: "member",
        catalogRole: "writer",
        model: "claude-haiku",
        state: "done",
        goal: "Update the verification register",
        elapsedMs: 61000n,
        name: "Register",
        startedAt: ago(400),
        endedAt: ago(339),
      }),
    ],
  });
}

const line = (seq: number, init: Record<string, unknown>) =>
  create(ChannelLineSchema, {
    channelSeq: BigInt(seq),
    kind: "message",
    senderKind: "agent",
    createdAt: { seconds: BigInt(T0 + seq * 60), nanos: 0 },
    ...init,
  });

function boardLines() {
  const lead = `${TEAM}.lead`;
  return [
    line(1, { senderTaskId: lead, content: "Plan approved. Backend first, frontend after the read model lands." }),
    line(2, { senderTaskId: `${TEAM}.backend`, threadRootTaskId: `${TEAM}.backend`, content: "Started on `ListTeams`. See #1 for the order." }),
    line(3, { senderTaskId: `${TEAM}.docs`, threadRootTaskId: `${TEAM}.docs`, kind: "result", content: "Verification register updated." }),
    line(4, {
      senderTaskId: `${TEAM}.backend`,
      threadRootTaskId: `${TEAM}.backend`,
      content: "Read model compiles:\n```go\nfunc (s *Service) ListTeams() {}\n```",
    }),
    line(5, { senderTaskId: `${TEAM}.tests`, threadRootTaskId: `${TEAM}.frontend`, kind: "failed", content: "2 specs failed on the dark theme screenshot." }),
    line(7, { senderTaskId: `${TEAM}.backend`, threadRootTaskId: `${TEAM}.backend`, kind: "rate_limit", content: "HTTP 429, retrying with backoff." }),
    line(6, {
      senderTaskId: `${TEAM}.frontend`,
      threadRootTaskId: `${TEAM}.frontend`,
      kind: "question",
      recipientTaskId: lead,
      content: "Should the tree collapse finished agents by default?",
    }),
  ];
}

const PROPOSAL_REQUEST = create(PendingRequestSchema, {
  requestId: "req-prop-1",
  incarnation: "inc-preview",
  sessionId: SESSION,
  tool: "fugue_team_propose",
  kind: "question",
  risk: "read",
  envTag: "dev",
  summary: "Assemble a 3-agent team for the Gate E1 board",
  body: "Estimated usage: 4% of the weekly quota. Fits the budget.",
  offeredOutcomes: ["answered", "cancelled"],
});

const DECISION_QUESTION = {
  question_id: "decision",
  prompt: "Decide on this team",
  options: ["approve", "approve_edited", "solo", "reject"].map((id) => ({ id, label: id })),
};

function proposedWorkItemsView() {
  const base = proposedView();
  return create(TeamViewSchema, {
    ...base,
    workItems: [
      create(TeamWorkItemSchema, {
        key: "PROJ-123",
        kind: WorkItemKind.JIRA,
        statusCategory: WorkItemStatusCategory.IN_PROGRESS,
        title: "Fix the retry policy for flaky vendor calls",
      }),
      create(TeamWorkItemSchema, {
        key: "OPS-41",
        kind: WorkItemKind.JIRA,
        statusCategory: WorkItemStatusCategory.TODO,
        title: "Rotate the deploy keys",
      }),
      create(TeamWorkItemSchema, {
        key: "UNK-9",
        kind: WorkItemKind.JIRA,
        unknownProject: true,
      }),
    ],
    tasks: base.tasks.map((t) => {
      if (t.catalogRole === "backend") {
        return create(TaskNodeSchema, {
          ...t,
          workItem: create(TeamWorkItemSchema, {
            key: "PROJ-118",
            kind: WorkItemKind.JIRA,
            statusCategory: WorkItemStatusCategory.IN_PROGRESS,
            title: "Webhook hardening for the event fan-out",
          }),
        });
      }
      if (t.catalogRole === "frontend") {
        return create(TaskNodeSchema, {
          ...t,
          workItem: create(TeamWorkItemSchema, {
            key: "PAY-7",
            kind: WorkItemKind.LOCAL,
            statusCategory: WorkItemStatusCategory.TODO,
            title: "Split the invoice draft from the send path",
          }),
        });
      }
      return t;
    }),
  });
}

const PREVIEW_WORK_ITEMS = [
  create(WorkItemSummarySchema, {
    itemId: "item-123",
    workspaceId: "ws-fugue",
    kind: WorkItemKind.JIRA,
    key: "PROJ-123",
    title: "Fix the retry policy for flaky vendor calls",
    statusCategory: WorkItemStatusCategory.IN_PROGRESS,
    updatedAt: ago(180),
  }),
  create(WorkItemSummarySchema, {
    itemId: "item-118",
    workspaceId: "ws-fugue",
    kind: WorkItemKind.JIRA,
    key: "PROJ-118",
    title: "Webhook hardening for the event fan-out",
    statusCategory: WorkItemStatusCategory.IN_PROGRESS,
    updatedAt: ago(900),
  }),
  create(WorkItemSummarySchema, {
    itemId: "item-41",
    workspaceId: "ws-fugue",
    kind: WorkItemKind.JIRA,
    key: "OPS-41",
    title: "Rotate the deploy keys",
    statusCategory: WorkItemStatusCategory.TODO,
    updatedAt: ago(3600),
  }),
  create(WorkItemSummarySchema, {
    itemId: "item-97",
    workspaceId: "ws-fugue",
    kind: WorkItemKind.JIRA,
    key: "PROJ-97",
    title: "Rate limits for the workbench API",
    statusCategory: WorkItemStatusCategory.DONE,
    updatedAt: ago(7200),
  }),
  create(WorkItemSummarySchema, {
    itemId: "item-7",
    workspaceId: "ws-fugue",
    kind: WorkItemKind.LOCAL,
    key: "PAY-7",
    title: "Split the invoice draft from the send path",
    statusCategory: WorkItemStatusCategory.TODO,
    updatedAt: ago(10800),
  }),
];

function previewFrameData(scene: TeamScene): FrameData {
  const pane =
    scene === "proposal" ||
    scene === "proposal-workitems" ||
    scene === "proposal-repos" ||
    scene === "proposal-repo-picker" ||
    scene === "proposal-base" ||
    scene === "proposal-scope" ||
    scene === "proposal-effort" ||
    scene === "proposal-model-effort" ||
    scene === "proposal-modes"
      ? { kind: "inbox" as const, title: "Approvals Inbox", subtitle: "1 pending request" }
      : { kind: "tasks" as const, title: "Team board", subtitle: "Gate E1 team board" };
  return { workspaces: SAMPLE_WORKSPACES, sessions: SAMPLE_SESSIONS, initialPanes: [pane], fillPanes: [pane] };
}

export function TeamPreview() {
  const theme = themeParam();
  const scene = sceneParam();

  const { hostData, manager } = useMemo(() => {
    const isProposal =
      scene === "proposal" ||
      scene === "proposal-workitems" ||
      scene === "proposal-repos" ||
      scene === "proposal-repo-picker" ||
      scene === "proposal-base" ||
      scene === "proposal-scope" ||
      scene === "proposal-effort" ||
      scene === "proposal-model-effort" ||
      scene === "proposal-modes";
    const view =
      scene === "proposal"
        ? proposedView()
        : scene === "proposal-workitems"
          ? proposedWorkItemsView()
          : scene === "proposal-scope"
            ? proposedScopeView()
            : scene === "proposal-repos"
              ? proposedReposView()
              : scene === "proposal-repo-picker"
                ? proposedRepoPickerView()
                : scene === "proposal-base"
                  ? proposedBaseView()
                  : scene === "proposal-effort"
                    ? proposedEffortView()
                    : scene === "proposal-model-effort"
                      ? proposedModelEffortView()
                      : scene === "proposal-modes"
                        ? proposedModesView()
                        : scene === "followup"
                          ? followUpView()
                          : scene === "usage"
                            ? usageView()
                            : scene === "controls"
                              ? controlsView()
                              : boardView();
    const usageWaiters: Array<() => void> = [];
    window.__teamPreviewUsage = {
      bump: () => {
        const target = view.tasks.find((t) => t.taskId === `${TEAM}.backend`);
        if (target?.usage)
          target.usage = usage(Number(target.usage.inputTokens) + 9000, Number(target.usage.outputTokens) + 1200, 18400, Number(target.usage.costMinor) + 11);
        for (const wake of usageWaiters.splice(0)) wake();
      },
    };
    const lines = isProposal ? [] : boardLines();
    const requests = isProposal ? [PROPOSAL_REQUEST] : [];
    const transport = createRouterTransport(({ service }) => {
      service(HostService, {
        hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview-1", incarnationId: "inc-preview" }),
        async *subscribe(req, ctx) {
          const state =
            req.topic === `team:${TEAM}`
              ? new TextEncoder().encode(
                  JSON.stringify({
                    lines: lines.map((l) => ({
                      channel_seq: Number(l.channelSeq),
                      kind: l.kind,
                      sender_kind: l.senderKind,
                      sender_task_id: l.senderTaskId,
                      recipient_task_id: l.recipientTaskId,
                      thread_root_task_id: l.threadRootTaskId,
                      source_seq: 0,
                      created_at: Number(l.createdAt?.seconds ?? 0n) * 1000,
                      content: l.content,
                    })),
                  }),
                )
              : req.topic === "quota"
                ? quotaSnapshot(scene)
                : req.topic === "interaction"
                  ? new TextEncoder().encode(
                      JSON.stringify(
                        requests.map((r) => ({
                          request_id: r.requestId,
                          incarnation: r.incarnation,
                          session_id: r.sessionId,
                          tool: r.tool,
                          kind: r.kind,
                          risk: r.risk,
                          env_tag: r.envTag,
                          summary: r.summary,
                          body: r.body,
                          offered_outcomes: r.offeredOutcomes,
                          // Only this scene offers the decisions, so the other scenes keep their disabled buttons and goldens.
                          ...(scene === "proposal-repo-picker" ? { questions: [DECISION_QUESTION] } : {}),
                        })),
                      ),
                    )
                  : new Uint8Array();
          yield create(SubscribeResponseSchema, { kind: { case: "snapshot", value: { sequence: 1n, incarnationId: "inc-preview", state } } });
          let sequence = 2n;
          while (!ctx.signal.aborted) {
            await new Promise<void>((resolve) => {
              if (req.topic === `team:${TEAM}`) usageWaiters.push(resolve);
              if (ctx.signal.aborted) resolve();
              else ctx.signal.addEventListener("abort", () => resolve(), { once: true });
            });
            if (ctx.signal.aborted) break;
            yield create(SubscribeResponseSchema, {
              kind: { case: "event", value: { sequence, type: "usage.updated", payload: new TextEncoder().encode("{}") } },
            });
            sequence += 1n;
          }
        },
      });
      service(TaskService, {
        listTeams: () => create(ListTeamsResponseSchema, { teams: view.summary ? [view.summary] : [] }),
        getTeam: () => create(GetTeamResponseSchema, { team: view }),
        pageChannel: () => create(PageChannelResponseSchema, { lines }),
        postChannelMessage: () => create(PostChannelMessageResponseSchema, { channelSeq: 7n }),
        followUpTask: (req) =>
          create(FollowUpTaskResponseSchema, {
            task: node("docs.f2", { parentTaskId: `${TEAM}.lead`, state: "running", followUpOf: req.taskId, followUpMode: "resumed" }),
            followUpMode: "resumed",
          }),
        // FUG-28: the fake host applies the control to the view it serves, so
        // the refetch after the mutation shows the stopped task or the fresh
        // queued attempt, exactly as the real host would.
        stopTask: (req) => {
          const target = view.tasks.find((t) => t.taskId === req.taskId);
          if (target) {
            target.state = "stopped";
            target.failureCode = "stopped_by_user";
          }
          return create(StopTaskResponseSchema, {
            task: target ?? node("gone", { parentTaskId: `${TEAM}.lead`, state: "stopped", failureCode: "stopped_by_user" }),
          });
        },
        restartTask: (req) => {
          const source = view.tasks.find((t) => t.taskId === req.taskId);
          if (source) source.state = "stopped";
          const fresh = node(`${req.taskId.split(".").pop() ?? "task"}.r1`, {
            parentTaskId: source?.parentTaskId ?? `${TEAM}.lead`,
            hierarchyRole: source?.hierarchyRole ?? "member",
            catalogRole: source?.catalogRole ?? "tester",
            model: source?.model ?? "claude-haiku",
            state: "queued",
            attempt: (source?.attempt ?? 1) + 1,
            retryOf: req.taskId,
            goal: source?.goal ?? "Restarted work",
          });
          view.tasks.push(fresh);
          return create(RestartTaskResponseSchema, { task: fresh });
        },
      });
      service(AccountService, { listAccounts: () => create(ListAccountsResponseSchema, { accounts: scene === "usage" ? PREVIEW_ACCOUNTS : [] }) });
      service(InteractionService, {
        listPending: () =>
          create(ListPendingResponseSchema, {
            sequence: 1n,
            requests: isProposal ? requests : [],
          }),
        answer: (req) => create(AnswerResponseSchema, { requestId: req.requestId, outcome: req.outcome }),
      });
      service(WorkItemService, {
        listWorkItems: () => create(ListWorkItemsResponseSchema, { items: PREVIEW_WORK_ITEMS }),
        createLocalWorkItem: (req) =>
          create(CreateLocalWorkItemResponseSchema, {
            item: create(WorkItemSchema, {
              itemId: "item-local-new",
              workspaceId: req.workspaceId,
              kind: WorkItemKind.LOCAL,
              key: "LOCAL-1",
              title: req.title,
              statusCategory: WorkItemStatusCategory.TODO,
            }),
          }),
      });
      service(SecretService, { listSecrets: () => create(ListSecretsResponseSchema, { secrets: [] }) });
      service(VaultService, {
        getStatus: () =>
          create(GetStatusResponseSchema, { status: create(VaultStatusSchema, { state: "unlocked", revision: 1n, incarnation: "inc-preview" }) }),
      });
      service(VendorService, {
        probeVendors: () =>
          create(ProbeVendorsResponseSchema, {
            probes: [
              {
                vendor: Vendor.CLAUDE,
                outcome: "ok",
                login: "logged_in",
                capability: { effort: true, permissionModeOptions: [{ id: "default" }, { id: "acceptEdits" }, { id: "plan" }, { id: "auto" }] },
              },
              { vendor: Vendor.AGY, outcome: "ok", login: "logged_in", capability: { effort: false } },
            ],
          }),
        listSessions: () =>
          create(ListSessionsResponseSchema, {
            sessions: [create(VendorSessionSchema, { sessionId: SESSION, workspaceId: "ws-fugue", vendor: Vendor.CLAUDE, model: "Claude Sonnet 4" })],
          }),
        // Only this scene lists models, so the other scenes keep their goldens.
        ...(scene === "proposal-model-effort"
          ? {
              listVendorModels: () =>
                create(ListVendorModelsResponseSchema, {
                  models: [
                    { id: MODEL_A, label: MODEL_A, efforts: ["high"], effortsKnown: true },
                    { id: MODEL_B, label: MODEL_B, efforts: ["high", "medium"], effortsKnown: true },
                  ],
                }),
            }
          : {}),
      });
    });
    const mgr = new HostConnectionManager({ transport });
    return { hostData: createHostData({ transport, manager: mgr }), manager: mgr };
  }, [scene]);

  useEffect(() => {
    manager.start();
    return () => {
      void manager.stop();
    };
  }, [manager]);

  const frameData = useMemo(() => previewFrameData(scene), [scene]);
  return (
    <HostDataProvider data={hostData}>
      <AppFrame initialTheme={theme} platformOverride="linux" initialPreset="1-up" data={frameData} />
    </HostDataProvider>
  );
}
