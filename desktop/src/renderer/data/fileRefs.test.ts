import { describe, expect, it } from "vitest";
import { mentionSegments, parseFileRef, parseLineSpec, SNIPPET_LINES, snippetRange } from "./fileRefs";

describe("parseFileRef", () => {
  it("reads a relative path with an optional line, range or line and column", () => {
    expect(parseFileRef("desktop/src/kit/PromptComposer.tsx")).toEqual({ path: "desktop/src/kit/PromptComposer.tsx" });
    expect(parseFileRef("cmd/fugue/main.go:42")).toEqual({ path: "cmd/fugue/main.go", lines: "42", line: 42 });
    expect(parseFileRef("FileBadge.tsx:10-25")).toEqual({ path: "FileBadge.tsx", lines: "10-25", line: 10, lineEnd: 25 });
    expect(parseFileRef("a/b.go:7:13")).toEqual({ path: "a/b.go", lines: "7", line: 7 });
  });

  it("reads absolute, home and dot paths, which a skill or a tool names", () => {
    expect(parseFileRef("~/.claude/skills/x/SKILL.md")).toEqual({ path: "~/.claude/skills/x/SKILL.md" });
    expect(parseFileRef("/home/u/repo/main.go:3")).toMatchObject({ path: "/home/u/repo/main.go", line: 3 });
    expect(parseFileRef("./scripts/run.sh")).toEqual({ path: "./scripts/run.sh" });
    expect(parseFileRef("../x/y.ts")).toEqual({ path: "../x/y.ts" });
    expect(parseFileRef("app/(group)/[id]/page.tsx")).toEqual({ path: "app/(group)/[id]/page.tsx" });
  });

  it("is undefined for code that is not a file", () => {
    for (const code of ["bun run check", "https://example.com/a.ts", "foo(bar).length", "e.g", "1.2.3", "/api/users", "a b/c.go", "x".repeat(600)]) {
      expect(parseFileRef(code), code).toBeUndefined();
    }
  });
});

describe("parseLineSpec", () => {
  it("reads a line and a range, and drops an inverted one", () => {
    expect(parseLineSpec("270")).toEqual({ line: 270 });
    expect(parseLineSpec("270-285")).toEqual({ line: 270, lineEnd: 285 });
    expect(parseLineSpec("285-270")).toEqual({ line: 285 });
    expect(parseLineSpec("x")).toEqual({});
    expect(parseLineSpec(undefined)).toEqual({});
  });
});

describe("snippetRange", () => {
  it("starts at the top when no line is named", () => {
    expect(snippetRange(undefined)).toEqual({ start: 1, end: SNIPPET_LINES });
  });

  it("shows a few lines above the line, never before line 1", () => {
    expect(snippetRange(42)).toEqual({ start: 38, end: 52 });
    expect(snippetRange(2)).toEqual({ start: 1, end: SNIPPET_LINES });
  });

  it("keeps a short range in view and clips a long one", () => {
    const short = snippetRange(100, 104);
    expect(short.start).toBeLessThanOrEqual(100);
    expect(short.end).toBeGreaterThanOrEqual(104);
    const long = snippetRange(100, 400);
    expect(long.end - long.start + 1).toBe(SNIPPET_LINES);
    expect(long.start).toBeLessThanOrEqual(100);
  });
});

describe("mentionSegments", () => {
  it("returns the text whole when there is no mention", () => {
    expect(mentionSegments("no mentions here")).toEqual([{ type: "text", text: "no mentions here" }]);
  });

  it("finds a file, a folder and a line in a sentence, and keeps the rest as text", () => {
    expect(mentionSegments("look at @src/a.ts:12, and @docs/ please")).toEqual([
      { type: "text", text: "look at " },
      { type: "mention", raw: "@src/a.ts:12", path: "src/a.ts", folder: false, line: 12 },
      { type: "text", text: ", and " },
      { type: "mention", raw: "@docs/", path: "docs", folder: true },
      { type: "text", text: " please" },
    ]);
  });

  it("leaves an e-mail address, a person and a URL as text", () => {
    for (const text of ["mail me at a@b.com", "ask @alice", "see @https://x.y/z", "@"]) {
      expect(mentionSegments(text)).toEqual([{ type: "text", text }]);
    }
  });

  it("drops the punctuation that ends a sentence and takes a mention at the start", () => {
    expect(mentionSegments("@README.md.")).toEqual([
      { type: "mention", raw: "@README.md", path: "README.md", folder: false },
      { type: "text", text: "." },
    ]);
  });

  it("refuses a traversal-looking word only by the host, but never makes `..` a name", () => {
    const segments = mentionSegments("@../secret/x.txt");
    expect(segments).toEqual([{ type: "mention", raw: "@../secret/x.txt", path: "../secret/x.txt", folder: false }]);
  });
});
