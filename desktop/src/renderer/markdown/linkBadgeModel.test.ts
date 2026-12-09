import { describe, expect, it } from "vitest";
import { classifyLink, isBareLink } from "./linkBadgeModel";

describe("classifyLink", () => {
  it.each([
    ["https://github.com/GalaxyFinX/non-prod-application-workload/pull/11702", "pull-request", "GalaxyFinX/non-prod-application-workload#11702"],
    ["https://github.com/o/r/pull/11702/files", "pull-request", "o/r#11702"],
    ["https://www.github.com/o/r/pull/7#issuecomment-1", "pull-request", "o/r#7"],
    ["https://github.com/o/r/pull/7?diff=split", "pull-request", "o/r#7"],
    ["https://github.com/o/r/issues/12", "issue", "o/r#12"],
    ["https://github.com/o/r/issues/12/", "issue", "o/r#12"],
    ["http://github.com/o/r/issues/12", "issue", "o/r#12"],
    ["https://github.com/o/r/commit/ABCDEF1234567890abcdef1234567890abcdef12", "commit", "o/r@abcdef1"],
    ["https://github.com/o/r/commit/abc1234#diff", "commit", "o/r@abc1234"],
    ["https://github.com/o/r", "repository", "o/r"],
    ["https://github.com/o/r/", "repository", "o/r"],
    ["https://github.com/o/r?tab=readme", "repository", "o/r"],
    ["https://linear.app/fugue/issue/FUG-123/featdesktop-show-bare-links", "linear", "FUG-123"],
    ["https://linear.app/fugue/issue/fug-123", "linear", "FUG-123"],
    ["https://acme.atlassian.net/browse/KEY-12", "jira", "KEY-12"],
    ["https://acme.atlassian.net/browse/KEY-12?focusedCommentId=1", "jira", "KEY-12"],
  ])("%s is a %s badge", (href, kind, label) => {
    expect(classifyLink(href)).toEqual({ kind, label });
  });

  it.each([
    ["https://docs.example.com", "docs.example.com"],
    ["https://docs.example.com/", "docs.example.com"],
    ["https://www.example.com/guide", "example.com/guide"],
    ["https://docs.example.com/guide/setup", "docs.example.com/…/setup"],
    ["https://docs.example.com/a/b/c/setup?x=1#top", "docs.example.com/…/setup"],
    ["https://docs.example.com/a/b/setup/", "docs.example.com/…/setup"],
    ["https://example.com:8443/x", "example.com:8443/x"],
    ["https://example.com/this-is-a-very-long-final-path-segment-name", "example.com/this-is-a-very-long-fin…"],
    ["https://example.com/caf%C3%A9", "example.com/café"],
    ["https://example.com/bad%E0%A4%A", "example.com/bad%E0%A4%A"],
  ])("%s is a generic link badge %s", (href, label) => {
    expect(classifyLink(href)).toEqual({ kind: "link", label });
  });

  it.each([
    ["https://github.com.evil.io/o/r/pull/1", "github.com.evil.io/…/1"],
    ["https://notgithub.com/o/r/pull/1", "notgithub.com/…/1"],
    ["https://evil.io/github.com/o/r/pull/1", "evil.io/…/1"],
    ["https://linear.app.evil.io/fugue/issue/FUG-1", "linear.app.evil.io/…/FUG-1"],
    ["https://atlassian.net/browse/KEY-1", "atlassian.net/…/KEY-1"],
    ["https://acme.atlassian.net.evil.io/browse/KEY-1", "acme.atlassian.net.evil.io/…/KEY-1"],
    ["https://github.com:444/o/r/pull/1", "github.com:444/…/1"],
  ])("look-alike %s is only a generic link", (href, label) => {
    expect(classifyLink(href)).toEqual({ kind: "link", label });
  });

  it.each([
    ["https://github.com/o/r/pull/abc", "github.com/…/abc"],
    ["https://github.com/o/r/commit/xyz", "github.com/…/xyz"],
    ["https://github.com/o/r/tree/main", "github.com/…/main"],
    ["https://github.com/o", "github.com/o"],
    ["https://linear.app/fugue/project/x", "linear.app/…/x"],
    ["https://acme.atlassian.net/wiki/spaces/X", "acme.atlassian.net/…/X"],
  ])("a GitHub, Linear or Jira page with no badge of its own, %s, is a generic link", (href, label) => {
    expect(classifyLink(href)).toEqual({ kind: "link", label });
  });

  it.each([
    "mailto:dev@example.test",
    "javascript:alert(1)",
    "file:///etc/passwd",
    "ftp://example.com/x",
    "not a url",
    "",
    "/relative/path",
    "https://user:pw@github.com/o/r/pull/1",
    "https://github.com@evil.io/o/r",
  ])("gives no badge for %j", (href) => {
    expect(classifyLink(href)).toBeUndefined();
  });
});

describe("isBareLink", () => {
  it("is true when the text is the address, with or without a trailing slash", () => {
    expect(isBareLink("https://a.test/x", "https://a.test/x")).toBe(true);
    expect(isBareLink(["https://a.test/x"], "https://a.test/x")).toBe(true);
    expect(isBareLink("https://a.test/x/", "https://a.test/x")).toBe(true);
    expect(isBareLink("https://a.test", "https://a.test/")).toBe(true);
  });

  it("is false for any other text or content", () => {
    expect(isBareLink("the PR", "https://a.test/x")).toBe(false);
    expect(isBareLink("https://a.test/y", "https://a.test/x")).toBe(false);
    expect(isBareLink(["see ", "https://a.test/x"], "https://a.test/x")).toBe(false);
    expect(isBareLink(undefined, "https://a.test/x")).toBe(false);
    expect(isBareLink({ type: "strong" }, "https://a.test/x")).toBe(false);
  });
});
