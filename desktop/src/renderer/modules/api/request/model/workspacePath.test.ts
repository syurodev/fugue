import { describe, expect, it } from "vitest";
import { relativeToRoot } from "./workspacePath";

describe("a chosen file as a path inside the workspace root", () => {
  it("makes it relative to the root", () => {
    expect(relativeToRoot("/home/dev/fugue/docs/a.txt", "/home/dev/fugue")).toBe("docs/a.txt");
    expect(relativeToRoot("/home/dev/fugue/docs/a.txt", "/home/dev/fugue/")).toBe("docs/a.txt");
  });

  it("refuses a file outside the root, a sibling that shares a prefix, the root itself and a dotdot", () => {
    expect(relativeToRoot("/home/dev/other/a.txt", "/home/dev/fugue")).toBeNull();
    expect(relativeToRoot("/home/dev/fugue-extra/a.txt", "/home/dev/fugue")).toBeNull();
    expect(relativeToRoot("/home/dev/fugue", "/home/dev/fugue")).toBeNull();
    expect(relativeToRoot("/home/dev/fugue/../x", "/home/dev/fugue")).toBeNull();
    expect(relativeToRoot("/x", "")).toBeNull();
  });
});
