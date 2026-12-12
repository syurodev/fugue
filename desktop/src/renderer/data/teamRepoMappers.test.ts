import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { TaskNodeSchema, TeamViewSchema, TeamWorkItemSchema } from "../../gen/fugue/tasks/v1/tasks_pb";
import { taskFromProto, viewFromProto, workItemChipFromProto } from "./teamMappers";

describe("repository and unresolvable work items (FUG-218)", () => {
  it("carries the repository of a task and defaults to the root", () => {
    expect(taskFromProto(create(TaskNodeSchema, { taskId: "t.a", repo: "fsap-audit-service" })).repo).toBe("fsap-audit-service");
    expect(taskFromProto(create(TaskNodeSchema, { taskId: "t.b" })).repo).toBe("");
  });

  it("carries the cannot-link-yet flag of a chip", () => {
    expect(workItemChipFromProto(create(TeamWorkItemSchema, { key: "FSAP-211", unresolvable: true }))?.unresolvable).toBe(true);
    expect(workItemChipFromProto(create(TeamWorkItemSchema, { key: "FSAP-210" }))?.unresolvable).toBe(false);
  });
});

describe("repository picker data (FUG-220)", () => {
  it("carries the repository names and the requirement of a proposed team", () => {
    const view = viewFromProto(create(TeamViewSchema, { repoRequired: true, repos: ["svc-a", "svc-b"] }));
    expect(view.repoRequired).toBe(true);
    expect(view.repos).toEqual(["svc-a", "svc-b"]);
  });

  it("defaults to no picker for a root that is itself a repository", () => {
    const view = viewFromProto(create(TeamViewSchema, {}));
    expect(view.repoRequired).toBe(false);
    expect(view.repos).toEqual([]);
  });
});
