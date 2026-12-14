import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { timestampFromMs } from "@bufbuild/protobuf/wkt";
import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { type AnswerRequest, AnswerResponseSchema } from "../../gen/fugue/interaction/v1/interaction_pb";
import {
  ChannelLineSchema,
  type FollowUpTaskRequest,
  FollowUpTaskResponseSchema,
  type GetTeamRequest,
  GetTeamResponseSchema,
  ListTeamsResponseSchema,
  PageChannelResponseSchema,
  type PostChannelMessageRequest,
  PostChannelMessageResponseSchema,
  PruneWorktreesResponseSchema,
  type RecoverTaskRequest,
  RecoverTaskResponseSchema,
  type RestartTaskRequest,
  RestartTaskResponseSchema,
  type StopTaskRequest,
  StopTaskResponseSchema,
  TaskNodeSchema,
  TeamSummarySchema,
  TeamViewSchema,
} from "../../gen/fugue/tasks/v1/tasks_pb";
import { hostError } from "../../testing/fakeHost";
import { until } from "../../testing/harness";
import { editsOf, initialDraft, proposalAnswer, setModel, toggleRemoved } from "./proposalModel";
import { queryKeys } from "./queryKeys";
import { channelOf } from "./teamStore";
import { TeamFailure, type TeamViewVM } from "./teamTypes";
import { jsonBytes } from "./testing/dataFixtures";
import { eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";
import { teamTopic } from "./topicRouter";

const wireLine = (seq: number, extra: Record<string, unknown> = {}) => ({
  channel_seq: seq,
  kind: "message",
  sender_kind: "agent",
  sender_task_id: "t1.api",
  thread_root_task_id: "t1.api",
  source_seq: seq,
  created_at: 1_700_000_000_000 + seq,
  content: `line ${seq}`,
  ...extra,
});

const task = (taskId: string, extra: MessageInitShape<typeof TaskNodeSchema> = {}) =>
  create(TaskNodeSchema, {
    taskId,
    hierarchyRole: "member",
    catalogRole: taskId.split(".")[1] ?? "",
    vendor: "claude",
    model: "opus",
    state: "running",
    ...extra,
  });

const teamView = (extra: { vaultLocked?: boolean; tasks?: ReturnType<typeof task>[] } = {}) =>
  create(GetTeamResponseSchema, {
    team: create(TeamViewSchema, {
      summary: create(TeamSummarySchema, {
        teamId: "t1",
        workspaceId: "w1",
        sessionId: "s1",
        state: "active",
        lastSeq: 7n,
        updatedAt: timestampFromMs(1_700_000_000_000),
      }),
      vaultLocked: extra.vaultLocked ?? false,
      title: "Ship it",
      brief: "brief",
      budget: { maxAgents: 6, maxDurationSeconds: 3600n },
      tasks: extra.tasks ?? [
        task("t1.lead", { hierarchyRole: "lead", catalogRole: "" }),
        task("t1.api", { parentTaskId: "t1.lead", lastChannelSeq: 3n, elapsedMs: 4000n }),
      ],
    }),
  });

const topicSnapshot = (lines: unknown[]) => snapshotMessage(0, "inc-A", jsonBytes({ lines }));

describe("team channel over the fake host (DA-E13)", () => {
  it("fills the store from the topic snapshot and appended events, and a replayed snapshot replaces by number", async () => {
    const layer = await startDataLayer({}, (request) => (request.topic === teamTopic("t1") ? [topicSnapshot([wireLine(2), wireLine(1)])] : []));
    await layer.connected();
    const release = layer.data.teams.watch("t1");
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 2);
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines.map((l) => l.channelSeq)).toEqual([1, 2]);

    layer.feeds.push(teamTopic("t1"), eventMessage(3, "channel.appended", jsonBytes(wireLine(3, { sender_kind: "user", recipient_task_id: "t1.api" }))));
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 3);
    const last = channelOf(layer.data.teams.store.getState(), "t1").lines[2];
    expect(last).toMatchObject({
      channelSeq: 3,
      senderKind: "user",
      recipientTaskId: "t1.api",
      threadRoot: "t1.api",
      content: "line 3",
      createdAtMs: 1_700_000_000_003,
    });

    // A resync restarts the stream; the new snapshot merges with what is held, so no line is lost or doubled.
    layer.feeds.resync(teamTopic("t1"));
    await until(() => layer.feeds.subscribedTo(teamTopic("t1")) >= 2);
    layer.feeds.push(teamTopic("t1"), snapshotMessage(0, "inc-A", jsonBytes({ lines: [wireLine(3, { content: "replayed" }), wireLine(4)] })));
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 4);
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines.map((l) => [l.channelSeq, l.content])).toEqual([
      [1, "line 1"],
      [2, "line 2"],
      [3, "replayed"],
      [4, "line 4"],
    ]);
    release();
  });

  it("drops a malformed line and keeps the rest; a sealed line carries no content", async () => {
    const layer = await startDataLayer({}, (request) =>
      request.topic === teamTopic("t1") ? [topicSnapshot([wireLine(1, { content: "" }), { channel_seq: "x" }, "junk", null, wireLine(2)])] : [],
    );
    await layer.connected();
    layer.data.teams.watch("t1");
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 2);
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines.map((l) => [l.channelSeq, l.content])).toEqual([
      [1, ""],
      [2, "line 2"],
    ]);
  });

  it("subscribes once for several views and drops the team's lines when the last one lets go", async () => {
    const layer = await startDataLayer({}, (request) => (request.topic === teamTopic("t1") ? [topicSnapshot([wireLine(1)])] : []));
    await layer.connected();
    const a = layer.data.teams.watch("t1");
    const b = layer.data.teams.watch("t1");
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 1);
    expect(layer.feeds.subscribedTo(teamTopic("t1"))).toBe(1);
    a();
    a();
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines).toHaveLength(1);
    b();
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines).toHaveLength(0);
  });

  it("pages older history and learns the history ended from a short page", async () => {
    const pages: bigint[] = [];
    const layer = await startDataLayer(
      {
        tasks: {
          pageChannel: (request) => {
            pages.push(request.before);
            return create(PageChannelResponseSchema, {
              lines: [create(ChannelLineSchema, { channelSeq: 1n, kind: "message", senderKind: "agent", content: "first", createdAt: timestampFromMs(5) })],
            });
          },
        },
      },
      (request) => (request.topic === teamTopic("t1") ? [topicSnapshot([wireLine(5)])] : []),
    );
    await layer.connected();
    layer.data.teams.watch("t1");
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 1);
    await layer.data.teams.loadOlder("t1");
    expect(pages).toEqual([5n]);
    expect(channelOf(layer.data.teams.store.getState(), "t1")).toMatchObject({ historyEnd: true });
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines.map((l) => l.channelSeq)).toEqual([1, 5]);
    await layer.data.teams.loadOlder("t1");
    expect(pages).toHaveLength(1);
  });

  it("drops an older page that arrives after the last watch let go", async () => {
    let open: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      open = resolve;
    });
    const layer = await startDataLayer(
      {
        tasks: {
          pageChannel: async () => {
            await gate;
            return create(PageChannelResponseSchema, {
              lines: [create(ChannelLineSchema, { channelSeq: 1n, kind: "message", senderKind: "agent", content: "late", createdAt: timestampFromMs(5) })],
            });
          },
        },
      },
      (request) => (request.topic === teamTopic("t1") ? [topicSnapshot([wireLine(5)])] : []),
    );
    await layer.connected();
    const release = layer.data.teams.watch("t1");
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 1);
    const pending = layer.data.teams.loadOlder("t1");
    release();
    open();
    await pending;
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines).toEqual([]);
  });

  it("opens sealed lines after an unlock by reading the newest page again", async () => {
    const layer = await startDataLayer(
      {
        tasks: {
          pageChannel: () =>
            create(PageChannelResponseSchema, {
              lines: [create(ChannelLineSchema, { channelSeq: 1n, kind: "message", senderKind: "agent", content: "now open" })],
            }),
        },
      },
      (request) => (request.topic === teamTopic("t1") ? [topicSnapshot([wireLine(1, { content: "" })])] : []),
    );
    await layer.connected();
    layer.data.teams.watch("t1");
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 1);
    await layer.data.teams.reloadChannel("t1");
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines[0]?.content).toBe("now open");
  });
});

describe("team usage signal over the fake host (FUG-29)", () => {
  it("marks the team read stale on a usage signal, leaves the team list alone, and keeps the channel as it was", async () => {
    const layer = await startDataLayer({}, (request) => (request.topic === teamTopic("t1") ? [topicSnapshot([wireLine(1)])] : []));
    await layer.connected();
    const client = layer.data.queryClient;
    const release = layer.data.teams.watch("t1");
    await until(() => channelOf(layer.data.teams.store.getState(), "t1").lines.length === 1);
    await client.fetchQuery({ queryKey: queryKeys.team("t1"), queryFn: () => ({}) });
    await client.fetchQuery({ queryKey: queryKeys.teams, queryFn: () => [] });
    expect(client.getQueryState(queryKeys.team("t1"))?.isInvalidated).toBe(false);

    layer.feeds.push(teamTopic("t1"), eventMessage(1, "usage.updated", jsonBytes({})));
    await until(() => client.getQueryState(queryKeys.team("t1"))?.isInvalidated === true);
    expect(client.getQueryState(queryKeys.teams)?.isInvalidated).toBe(false);
    expect(channelOf(layer.data.teams.store.getState(), "t1").lines).toHaveLength(1);
    release();
  });
});

describe("team reads and writes over the fake host", () => {
  it("lists teams and maps the read model, keeping sealed fields as the host sent them", async () => {
    const layer = await startDataLayer({
      tasks: {
        listTeams: () =>
          create(ListTeamsResponseSchema, {
            teams: [create(TeamSummarySchema, { teamId: "t1", state: "proposed", taskCount: 3, runningCount: 1, askingCount: 1, failedCount: 1 })],
          }),
        getTeam: (request: GetTeamRequest) => {
          expect(request.teamId).toBe("t1");
          return teamView({ vaultLocked: true, tasks: [task("t1.api", { goal: "", writeScope: [], dependsOn: ["t1.db"] })] });
        },
      },
    });
    await layer.connected();
    expect(await layer.data.teams.actions.listTeams()).toMatchObject([{ teamId: "t1", state: "proposed", taskCount: 3, askingCount: 1, failedCount: 1 }]);
    const view = await layer.data.teams.actions.getTeam("t1");
    expect(view).toMatchObject({
      vaultLocked: true,
      title: "Ship it",
      budget: { maxAgents: 6, maxDurationSeconds: 3600 },
      summary: { teamId: "t1", lastSeq: 7 },
    });
    expect(view.tasks[0]).toMatchObject({ taskId: "t1.api", goal: "", dependsOn: ["t1.db"] });
  });

  it("posts with one command id per attempt and the mention's recipient, returning the new #n", async () => {
    const posts: PostChannelMessageRequest[] = [];
    const layer = await startDataLayer({
      tasks: {
        postChannelMessage: (request) => {
          posts.push(request);
          return create(PostChannelMessageResponseSchema, { channelSeq: 42n });
        },
      },
    });
    await layer.connected();
    const seq = await layer.data.teams.actions.postChannelMessage({ teamId: "t1", threadTaskId: "t1.api", toTaskId: "t1.docs", text: "@docs hello" }, "cmd-1");
    expect(seq).toBe(42);
    expect(posts[0]).toMatchObject({ commandId: "cmd-1", teamId: "t1", threadTaskId: "t1.api", toTaskId: "t1.docs", text: "@docs hello" });
  });

  it("recovers a task and prunes worktrees, counting what the host removed", async () => {
    const recovers: RecoverTaskRequest[] = [];
    const layer = await startDataLayer({
      tasks: {
        recoverTask: (request) => {
          recovers.push(request);
          return create(RecoverTaskResponseSchema, { task: task("t1.api", { state: "running" }) });
        },
        pruneWorktrees: () => create(PruneWorktreesResponseSchema, { removedWorktrees: ["a", "b"], removedBranches: ["x"] }),
      },
    });
    await layer.connected();
    expect(await layer.data.teams.actions.recoverTask("t1", "t1.api", "keep_diff", "cmd-2")).toMatchObject({ taskId: "t1.api", state: "running" });
    expect(recovers[0]).toMatchObject({ commandId: "cmd-2", teamId: "t1", taskId: "t1.api", decision: "keep_diff" });
    expect(await layer.data.teams.actions.pruneWorktrees()).toEqual({ removedWorktrees: 2, removedBranches: 1 });
  });

  it("follows up a done task: sends the command id and scope, and maps the new task and its mode", async () => {
    const sent: FollowUpTaskRequest[] = [];
    const layer = await startDataLayer({
      tasks: {
        followUpTask: (request) => {
          sent.push(request);
          if (request.message === "again") throw hostError("fixed sentence", Code.FailedPrecondition, "tasks.task_not_done");
          return create(FollowUpTaskResponseSchema, {
            task: task("t1.api.f1", { followUpOf: "t1.api", followUpMode: "fresh", followUpReason: "no_handle" }),
            followUpMode: "fresh",
            freshReason: "no_handle",
          });
        },
      },
    });
    await layer.connected();
    const input = { teamId: "t1", taskId: "t1.api", message: "also add tests", writeScope: ["internal/**"] };
    const result = await layer.data.teams.actions.followUpTask(input, "cmd-9");
    expect(sent[0]).toMatchObject({ commandId: "cmd-9", teamId: "t1", taskId: "t1.api", message: "also add tests", writeScope: ["internal/**"] });
    expect(result).toMatchObject({
      mode: "fresh",
      freshReason: "no_handle",
      task: { taskId: "t1.api.f1", followUpOf: "t1.api", followUpMode: "fresh", followUpReason: "no_handle" },
    });
    await expect(layer.data.teams.actions.followUpTask({ ...input, message: "again" }, "cmd-10")).rejects.toMatchObject({ kind: "task_not_done" });
  });

  it("stops and restarts a task, carrying the command id and the expected revision, and maps the typed refusals", async () => {
    const stops: StopTaskRequest[] = [];
    const restarts: RestartTaskRequest[] = [];
    const layer = await startDataLayer({
      tasks: {
        stopTask: (request) => {
          stops.push(request);
          if (request.taskId === "t1.stale") throw hostError("fixed sentence", Code.FailedPrecondition, "tasks.revision_conflict");
          return create(StopTaskResponseSchema, { task: task("t1.api", { state: "stopped", failureCode: "stopped_by_user" }) });
        },
        restartTask: (request) => {
          restarts.push(request);
          if (request.taskId === "t1.busy") throw hostError("fixed sentence", Code.FailedPrecondition, "tasks.task_not_restartable");
          return create(RestartTaskResponseSchema, { task: task("t1.api.r1", { state: "queued", attempt: 2, retryOf: "t1.api" }) });
        },
      },
    });
    await layer.connected();
    const stopped = await layer.data.teams.actions.stopTask({ teamId: "t1", taskId: "t1.api", expectedRevision: 7 }, "cmd-stop");
    expect(stops[0]).toMatchObject({ commandId: "cmd-stop", teamId: "t1", taskId: "t1.api", expectedRevision: 7n });
    expect(stopped).toMatchObject({ taskId: "t1.api", state: "stopped", failureCode: "stopped_by_user" });
    const restarted = await layer.data.teams.actions.restartTask({ teamId: "t1", taskId: "t1.api", expectedRevision: 8 }, "cmd-restart");
    expect(restarts[0]).toMatchObject({ commandId: "cmd-restart", teamId: "t1", taskId: "t1.api", expectedRevision: 8n });
    expect(restarted).toMatchObject({ taskId: "t1.api.r1", state: "queued", attempt: 2, retryOf: "t1.api" });
    await expect(layer.data.teams.actions.stopTask({ teamId: "t1", taskId: "t1.stale", expectedRevision: 7 }, "cmd-11")).rejects.toMatchObject({
      kind: "revision_conflict",
    });
    await expect(layer.data.teams.actions.restartTask({ teamId: "t1", taskId: "t1.busy", expectedRevision: 9 }, "cmd-12")).rejects.toMatchObject({
      kind: "task_not_restartable",
    });
  });

  it("classifies failures by public code and never carries the host's text", async () => {
    const fail = (code: string, rpc: Code) => () => {
      throw hostError("raw host text with /secret/path", rpc, code);
    };
    const layer = await startDataLayer({
      tasks: {
        getTeam: fail("tasks.team_not_found", Code.NotFound),
        postChannelMessage: fail("vault.locked", Code.FailedPrecondition),
        recoverTask: fail("tasks.task_not_unknown", Code.FailedPrecondition),
        pageChannel: fail("tasks.send_rate_limited", Code.ResourceExhausted),
        listTeams: () => {
          throw new ConnectError("down", Code.Unavailable);
        },
        pruneWorktrees: () => {
          throw new ConnectError("boom", Code.Internal);
        },
      },
    });
    await layer.connected();
    const a = layer.data.teams.actions;
    await expect(a.getTeam("t1")).rejects.toMatchObject({ kind: "team_not_found", publicCode: "tasks.team_not_found" });
    await expect(a.postChannelMessage({ teamId: "t1", threadTaskId: "", toTaskId: "", text: "x" }, "c")).rejects.toMatchObject({ kind: "vault_locked" });
    await expect(a.recoverTask("t1", "x", "resume", "c")).rejects.toMatchObject({ kind: "task_not_unknown" });
    await expect(a.pageChannel("t1", 0)).rejects.toMatchObject({ kind: "send_rate_limited" });
    await expect(a.listTeams()).rejects.toMatchObject({ kind: "unavailable" });
    const failure = await a.pruneWorktrees().catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(TeamFailure);
    expect(failure).toMatchObject({ kind: "failed" });
    expect(String((failure as Error).message)).not.toContain("boom");
    expect(JSON.stringify(failure)).not.toContain("secret");
  });
});

describe("DA-E07: the host receives the edited proposal", () => {
  it("answers the decision question with the edit document after a model edit and a removed node", async () => {
    const answered: AnswerRequest[] = [];
    const layer = await startDataLayer({
      interaction: {
        answer: (request) => {
          answered.push(request);
          return create(AnswerResponseSchema, { requestId: request.requestId, outcome: request.outcome });
        },
      },
      tasks: {
        getTeam: () =>
          teamView({
            tasks: [
              task("t1.lead", { hierarchyRole: "lead", catalogRole: "" }),
              task("t1.api", { parentTaskId: "t1.lead", state: "proposed" }),
              task("t1.ui", { parentTaskId: "t1.lead", state: "proposed", vendor: "codex", model: "gpt-5" }),
            ],
          }),
      },
    });
    await layer.connected();
    const view: TeamViewVM = await layer.data.teams.actions.getTeam("t1");
    const draft = toggleRemoved(setModel(initialDraft(view), "ui", "gpt-5-mini"), "api");
    const request = {
      requestId: "req-1",
      incarnation: "inc-A",
      sessionId: "s1",
      tool: "fugue_team_propose",
      kind: "question",
      risk: "",
      envTag: "",
      summary: "Ship it",
      detail: "",
      body: "",
      offeredOutcomes: ["answered"],
      options: [],
      grantScopeLabel: "",
      questions: [
        {
          questionId: "decision",
          prompt: "",
          header: "",
          options: [{ id: "approve_edited", label: "", description: "" }],
          multiSelect: false,
          allowText: true,
          secret: false,
        },
      ],
    };
    const input = proposalAnswer(request, "approve_edited", "", editsOf(view, draft));
    expect(input).not.toBeNull();
    if (input) await layer.data.interactions.answer(input);
    const [sent] = answered;
    expect(sent).toMatchObject({ requestId: "req-1", incarnation: "inc-A", outcome: "answered" });
    expect(sent?.answers).toHaveLength(1);
    expect(sent?.answers[0]?.questionId).toBe("decision");
    expect(sent?.answers[0]?.optionIds).toEqual(["approve_edited"]);
    expect(JSON.parse(sent?.answers[0]?.text ?? "")).toEqual({ version: 1, roles: [{ name: "ui", model: "gpt-5-mini" }], remove_tasks: ["api"] });
  });
});
