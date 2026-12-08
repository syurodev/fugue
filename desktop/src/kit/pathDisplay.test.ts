import { describe, expect, it } from "vitest";
import { foldPaths, PATH_MAX_CHARS, shortenPath } from "./pathDisplay";

const LONG = "core/src/main/java/com/finx/fsapconfig/core/gateway/ApiPolicyLookupService.java";

describe("shortenPath", () => {
  it("leaves a short path as it is", () => {
    expect(shortenPath("internal/tasks/**")).toEqual({ head: "", tail: "internal/tasks/**" });
  });

  it("keeps the last segment of a long path", () => {
    const { head, tail } = shortenPath(LONG);
    expect(tail).toBe("ApiPolicyLookupService.java");
    expect(head.startsWith("…/")).toBe(true);
    expect(head.endsWith("/")).toBe(true);
    expect(head.length + tail.length).toBeLessThanOrEqual(PATH_MAX_CHARS);
    expect(LONG.endsWith(head.slice(2) + tail)).toBe(true);
  });

  it("cuts the middle of a file name that is itself too long", () => {
    const name = `${"A".repeat(60)}Service.java`;
    const { tail } = shortenPath(`a/b/${name}`, 30);
    expect(tail.length).toBeLessThanOrEqual(28);
    expect(tail.endsWith("Service.java")).toBe(true);
    expect(tail).toContain("…");
  });

  it("shortens a long path with no separator", () => {
    const { head, tail } = shortenPath("x".repeat(100), 20);
    expect(head).toBe("");
    expect(tail.length).toBe(20);
  });

  it("keeps a trailing slash on a directory", () => {
    const { tail } = shortenPath(`${"d/".repeat(40)}generated/`, 30);
    expect(tail).toBe("generated/");
  });
});

describe("foldPaths", () => {
  const paths = Array.from({ length: 25 }, (_, i) => `p${i}`);
  it("folds past the limit", () => {
    expect(foldPaths(paths, 6, false)).toEqual({ shown: paths.slice(0, 6), hidden: 19 });
  });
  it("shows all when expanded or short", () => {
    expect(foldPaths(paths, 6, true)).toEqual({ shown: paths, hidden: 0 });
    expect(foldPaths(paths.slice(0, 6), 6, false).hidden).toBe(0);
  });
});
