import { describe, expect, it } from "vitest";
import type { VendorSessionVM, WorkspaceVM } from "./composerTypes";
import { closedByRealError, deriveFrameSessions, deriveFrameWorkspaces, newSessionBlock, sessionStatus } from "./frameModel";
import type { PendingInteractionVM } from "./types";

const request = (requestId: string, sessionId: string): PendingInteractionVM => ({ requestId, sessionId }) as PendingInteractionVM;

const session = (id: string, over: Partial<VendorSessionVM> = {}): VendorSessionVM => ({
  sessionId: id,
  vendor: "claude",
  state: "ready",
  waitingReason: "",
  workspaceId: "ws1",
  rootName: "desktop",
  model: "claude-sonnet-4-6",
  effort: "",
  title: "",
  permissionMode: "",
  pendingPermissionMode: "",
  closeReason: "",
  resumable: false,
  resumeBlock: "",
  lastTurnUnknown: false,
  activity: "",
  activityThinkingTokens: 0,
  subagentParentItemId: "",
  subagentEvents: 0,
  backgroundAgents: 0,
  teamId: "",
  leadSessionId: "",
  roleName: "",
  branch: "",
  worktreePath: "",
  availablePermissionModes: [],
  createdAt: "2026-12-01T00:00:00Z",
  updatedAt: "2026-12-01T00:00:00Z",
  ...over,
});

describe("session status from the host's own data", () => {
  it.each([
    ["ready", "ready"],
    ["running", "running"],
    ["starting", "running"],
    ["awaiting_approval", "needs_approval"],
    ["waiting", "waiting"],
    ["detached", "ready"],
    ["closed", "ready"],
  ] as const)("maps the host state %s to %s", (state, status) => {
    expect(sessionStatus(session("s", { state }), 0).status).toBe(status);
  });

  it("says why a session waits, in words, and keeps an unknown reason as the host sent it", () => {
    expect(sessionStatus(session("s", { state: "waiting", waitingReason: "vault_locked" }), 0)).toEqual({ status: "waiting", detail: "vault locked" });
    expect(sessionStatus(session("s", { state: "waiting", waitingReason: "new_reason" }), 0).detail).toBe("new_reason");
  });

  it("shows a closed session without a stacked detail, and a detached one as detached", () => {
    expect(sessionStatus(session("s", { state: "closed" }), 0)).toEqual({ status: "ready" });
    expect(sessionStatus(session("s", { state: "detached" }), 0)).toEqual({ status: "ready", detail: "detached" });
  });

  it("keeps a session between turns running while it has subagents in the background", () => {
    expect(sessionStatus(session("s", { state: "ready", backgroundAgents: 2 }), 0)).toEqual({ status: "running", detail: "2 in background" });
    expect(sessionStatus(session("s", { state: "ready", backgroundAgents: 0 }), 0)).toEqual({ status: "ready" });
    expect(sessionStatus(session("s", { state: "waiting", backgroundAgents: 1 }), 0).status).toBe("waiting");
  });

  it("needs approval while a request of the session is pending, even when the host says running", () => {
    expect(sessionStatus(session("s", { state: "running" }), 2)).toEqual({ status: "needs_approval", detail: "2 requests" });
  });

  it("never reports failed: the host has no failed session state", () => {
    for (const state of ["ready", "running", "starting", "awaiting_approval", "waiting", "detached", "closed", "unknown"]) {
      expect(sessionStatus(session("s", { state }), 0).status).not.toBe("failed");
    }
  });
});

describe("frame sessions", () => {
  it("sorts newest activity first and counts pending requests per session", () => {
    const sessions = [
      session("old", { updatedAt: "2026-11-01T00:00:00Z" }),
      session("new", { updatedAt: "2026-12-02T00:00:00Z", state: "running" }),
      session("mid", { updatedAt: "2026-11-20T00:00:00Z", workspaceId: "ws2" }),
    ];
    const out = deriveFrameSessions(sessions, [request("r1", "mid"), request("r2", "mid"), request("r3", "other")]);
    expect(out.map((s) => s.id)).toEqual(["new", "mid", "old"]);
    expect(out.find((s) => s.id === "mid")).toMatchObject({ workspaceId: "ws2", status: "needs_approval", pendingCount: 2 });
    expect(out.find((s) => s.id === "new")).toMatchObject({ status: "running" });
    expect(out.find((s) => s.id === "new")?.pendingCount).toBeUndefined();
  });

  it("sorts a session with no usable time last and titles it from vendor and root", () => {
    const out = deriveFrameSessions([session("a", { updatedAt: "" }), session("b", { vendor: "codex", rootName: "core" })], []);
    expect(out.map((s) => s.id)).toEqual(["b", "a"]);
    expect(out[0]?.title).toBe("Codex · core");
    expect(out[0]?.vendor).toBe("codex");
  });

  it("shows the vendor's title, as plain text, and falls back to vendor and root without one (FUG-215)", () => {
    const out = deriveFrameSessions(
      [session("a", { title: "Bloom filter false positives" }), session("b", { title: "**bold** [link](http://x) <b>tag</b>" }), session("c", { title: "" })],
      [],
    );
    expect(out.map((s) => s.title).sort()).toEqual(["**bold** [link](http://x) <b>tag</b>", "Bloom filter false positives", "Claude · desktop"].sort());
  });

  it("keeps the workspaces the host listed, in order", () => {
    expect(
      deriveFrameWorkspaces([
        { id: "b", name: "B" },
        { id: "a", name: "A" },
      ]),
    ).toEqual([
      { id: "b", name: "B" },
      { id: "a", name: "A" },
    ]);
  });
});

describe("quick new session block (FUG-122)", () => {
  const ws = (roots: WorkspaceVM["roots"]): WorkspaceVM => ({ id: "ws1", name: "Fugue", roots });

  it("blocks nothing while the workspace is loading, or when it has a usable root", () => {
    expect(newSessionBlock(undefined)).toBeNull();
    expect(newSessionBlock(ws([{ name: "main", missing: false }]))).toBeNull();
  });

  it("names the workspace and the fix when it has no root, or only missing ones", () => {
    expect(newSessionBlock(ws([]))).toBe("Fugue has no source folder. Add one in Workspace settings.");
    expect(newSessionBlock(ws([{ name: "main", missing: true }]))).toContain("no source folder");
  });
});

describe("a close that is a real error", () => {
  it.each(["vendor_exit", "actor_failure"])("counts %s", (closeReason) => {
    expect(closedByRealError(session("s", { closeReason, resumable: true }))).toBe(true);
  });

  it.each(["host_stop", "user_request", ""])("treats %j with a resumable session as quiet", (closeReason) => {
    expect(closedByRealError(session("s", { closeReason, resumable: true }))).toBe(false);
  });

  it("counts a session that cannot resume with a reason, and not one with no reason", () => {
    expect(closedByRealError(session("s", { closeReason: "host_stop", resumable: false, resumeBlock: "no_handle" }))).toBe(true);
    expect(closedByRealError(session("s", { closeReason: "user_request", resumable: false, resumeBlock: "" }))).toBe(false);
  });

  it("marks only closed sessions in the sidebar list", () => {
    const [a, b, c] = deriveFrameSessions(
      [
        session("a", { state: "closed", closeReason: "vendor_exit", updatedAt: "2026-12-03T00:00:00Z" }),
        session("b", { state: "closed", closeReason: "user_request", resumable: true, updatedAt: "2026-12-02T00:00:00Z" }),
        session("c", { state: "ready", closeReason: "vendor_exit", updatedAt: "2026-12-01T00:00:00Z" }),
      ],
      [],
    );
    expect([a?.closed, a?.closedByError]).toEqual([true, true]);
    expect([b?.closed, b?.closedByError]).toEqual([true, undefined]);
    expect([c?.closed, c?.closedByError]).toEqual([undefined, undefined]);
  });
});
