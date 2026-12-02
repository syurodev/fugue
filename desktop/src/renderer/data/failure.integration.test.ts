import { create, toBinary } from "@bufbuild/protobuf";
import { Code, createClient, createRouterTransport } from "@connectrpc/connect";
import { describe, expect, it, vi } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { TaskService } from "../../gen/fugue/tasks/v1/tasks_pb";
import { VendorService } from "../../gen/fugue/vendors/v1/vendors_pb";
import { connectError } from "../rpc/errorDetails";
import { createFailureActions } from "./failureActions";
import { FailureActionError } from "./failureModel";

describe("createFailureActions integration (FUG-149)", () => {
  it("resumes and closes a detached session and notifies onSessionsChanged", async () => {
    const resumed: string[] = [];
    const closed: string[] = [];
    const transport = createRouterTransport(({ service }) => {
      service(VendorService, {
        resumeSession(req) {
          expect(req.commandId).toBeTruthy();
          resumed.push(req.sessionId);
          return {};
        },
        closeSession(req) {
          expect(req.commandId).toBeTruthy();
          closed.push(req.sessionId);
          return {};
        },
      });
      service(TaskService, {});
    });

    const onSessionsChanged = vi.fn();
    const actions = createFailureActions({
      vendors: createClient(VendorService, transport),
      tasks: createClient(TaskService, transport),
      onSessionsChanged,
    });

    await actions.resumeSession("sess-detached-1");
    await actions.closeSession("sess-detached-2");

    expect(resumed).toEqual(["sess-detached-1"]);
    expect(closed).toEqual(["sess-detached-2"]);
    expect(onSessionsChanged).toHaveBeenCalledTimes(2);
  });

  it("lists unknown tasks with diff summary and submits RecoverTask decisions", async () => {
    const decisions: Array<{ teamId: string; taskId: string; decision: string }> = [];
    const transport = createRouterTransport(({ service }) => {
      service(VendorService, {});
      service(TaskService, {
        listTeams() {
          return { teams: [{ teamId: "team-1", workspaceId: "ws-1", sessionId: "sess-1", state: "running" }] };
        },
        getTeam(req) {
          return {
            team: {
              summary: { teamId: req.teamId, workspaceId: "ws-1", sessionId: "sess-1", state: "running" },
              vaultLocked: false,
              tasks: [
                { taskId: "task-ok", state: "done", catalogRole: "reviewer" },
                { taskId: "task-unk", state: "unknown", catalogRole: "implementer", goal: "Apply migration", failureCode: "commit_unknown" },
              ],
              diffText: req.diffTaskId === "task-unk" ? "diff --git a/a.go b/a.go\n+func ok() {}" : "",
              diffTruncated: false,
            },
          };
        },
        recoverTask(req) {
          expect(req.commandId).toBeTruthy();
          decisions.push({ teamId: req.teamId, taskId: req.taskId, decision: req.decision });
          return {};
        },
      });
    });

    const actions = createFailureActions({
      vendors: createClient(VendorService, transport),
      tasks: createClient(TaskService, transport),
    });

    const unknown = await actions.listUnknownTasks();
    expect(unknown).toHaveLength(1);
    expect(unknown[0]).toMatchObject({
      teamId: "team-1",
      taskId: "task-unk",
      role: "implementer",
      worktreeState: "dirty",
      diffText: "diff --git a/a.go b/a.go\n+func ok() {}",
    });

    await actions.recoverTask({ teamId: "team-1", taskId: "task-unk", decision: "continue" });
    await actions.recoverTask({ teamId: "team-1", taskId: "task-unk", decision: "keep_diff" });
    await actions.recoverTask({ teamId: "team-1", taskId: "task-unk", decision: "cancel" });

    expect(decisions).toEqual([
      { teamId: "team-1", taskId: "task-unk", decision: "continue" },
      { teamId: "team-1", taskId: "task-unk", decision: "keep_diff" },
      { teamId: "team-1", taskId: "task-unk", decision: "cancel" },
    ]);
  });

  it("classifies RPC errors without leaking rawMessage", async () => {
    const transport = createRouterTransport(({ service }) => {
      service(VendorService, {
        resumeSession() {
          const detail = toBinary(ErrorDetailSchema, create(ErrorDetailSchema, { code: "vault.locked" }));
          throw connectError("LEAKED_SECRET_PATH=/home/user/.vault", Code.FailedPrecondition, [{ type: ErrorDetailSchema.typeName, value: detail }]);
        },
      });
      service(TaskService, {});
    });

    const actions = createFailureActions({
      vendors: createClient(VendorService, transport),
      tasks: createClient(TaskService, transport),
    });

    let caught: unknown;
    try {
      await actions.resumeSession("sess-1");
    } catch (err) {
      caught = err;
    }
    expect(caught).toBeInstanceOf(FailureActionError);
    if (caught instanceof FailureActionError) {
      expect(caught.classified.code).toBe("vault.locked");
      expect(caught.classified.message).not.toContain("LEAKED_SECRET_PATH");
    }
  });
});
