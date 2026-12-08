// One workspace with a team and two branches (`?app-host=1&scenario=tree`, FUG-230): on `main` a lead with three
// members (each in its own task worktree) and a lone session, and on `feature/login` a session in a separate
// worktree. Ages count back from the page load, so a row reads `2m` on any day.

import { create } from "@bufbuild/protobuf";
import { Vendor, type VendorSession, VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";

const MIN = 60_000;
const iso = (agoMs: number) => new Date(Date.now() - agoMs).toISOString();

const base = { workspaceId: "ws1", effort: "medium", permissionMode: "auto", availablePermissionModes: [] as string[], rootName: "desktop" };
const team = { teamId: "team-1", leadSessionId: "tree-lead" };

export function treeSessions(): VendorSession[] {
  return [
    {
      ...base,
      ...team,
      sessionId: "tree-lead",
      vendor: Vendor.CLAUDE,
      state: "running",
      model: "claude-opus-4-7",
      title: "Ship the team sidebar",
      roleName: "lead",
      branch: "main",
      updatedAt: iso(MIN),
    },
    {
      ...base,
      ...team,
      sessionId: "tree-architect",
      vendor: Vendor.CLAUDE,
      state: "ready",
      model: "claude-sonnet-4-6",
      title: "Design the tree",
      roleName: "architect",
      branch: "fugue/task/tree-architect",
      worktreePath: "/home/dev/.fugue/worktrees/tree-architect",
      updatedAt: iso(12 * MIN),
    },
    {
      ...base,
      ...team,
      sessionId: "tree-backend",
      vendor: Vendor.CODEX,
      state: "running",
      model: "gpt-5.2-codex",
      title: "Add the host fields",
      roleName: "backend-implementer-with-a-very-long-role-name",
      branch: "fugue/task/tree-backend",
      worktreePath: "/home/dev/.fugue/worktrees/tree-backend",
      updatedAt: iso(2 * MIN),
    },
    {
      ...base,
      ...team,
      sessionId: "tree-tester",
      vendor: Vendor.AGY,
      state: "waiting",
      waitingReason: "quota",
      model: "gemini-3.8-flash",
      title: "Cover the keyboard",
      roleName: "tester",
      branch: "fugue/task/tree-tester",
      worktreePath: "/home/dev/.fugue/worktrees/tree-tester",
      updatedAt: iso(31 * MIN),
    },
    {
      ...base,
      sessionId: "tree-lone",
      vendor: Vendor.CODEX,
      state: "ready",
      model: "gpt-5.2-codex",
      title: "Review the release notes and check that every link in them still resolves",
      branch: "main",
      updatedAt: iso(90 * MIN),
    },
    {
      ...base,
      sessionId: "tree-login",
      vendor: Vendor.CLAUDE,
      state: "ready",
      model: "claude-sonnet-4-6",
      title: "Fix the login redirect",
      branch: "feature/login",
      worktreePath: "/home/dev/work/fugue-login",
      updatedAt: iso(180 * MIN),
    },
  ].map((s) => create(VendorSessionSchema, s));
}
