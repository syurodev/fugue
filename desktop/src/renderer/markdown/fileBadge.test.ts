import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FileRefsContext, fileRefKey, markFileMissing } from "../data";
import { FileBadge, parseFileRef } from "./FileBadge";

describe("parseFileRef", () => {
  it("parses file paths with optional line or range", () => {
    expect(parseFileRef("desktop/src/kit/PromptComposer.tsx")).toEqual({ path: "desktop/src/kit/PromptComposer.tsx" });
    expect(parseFileRef("cmd/fugue/main.go:42")).toMatchObject({ path: "cmd/fugue/main.go", lines: "42", line: 42 });
    expect(parseFileRef("FileBadge.tsx:10-25")).toMatchObject({ path: "FileBadge.tsx", lines: "10-25", line: 10, lineEnd: 25 });
  });

  it("returns undefined for non-file code spans", () => {
    expect(parseFileRef("bun run check")).toBeUndefined();
    expect(parseFileRef("https://example.com/a.ts")).toBeUndefined();
  });
});

describe("FileBadge with vscode-symbols FileTypeIcon", () => {
  it("renders file-type SVG icons with theme palette classes and zero raw hex", () => {
    const tsHtml = renderToStaticMarkup(createElement(FileBadge, { path: "desktop/src/kit/fileIconData.ts" }));
    expect(tsHtml).toContain('data-part="file-badge"');
    expect(tsHtml).toContain("text-[var(--palette-blue)]");
    expect(tsHtml).not.toMatch(/#[0-9a-fA-F]{3,8}/);

    const goHtml = renderToStaticMarkup(createElement(FileBadge, { path: "cmd/fugue/main.go", lines: "12-18" }));
    expect(goHtml).toContain("text-[var(--palette-blue)]");
    expect(goHtml).toContain(":12-18");

    const dockerHtml = renderToStaticMarkup(createElement(FileBadge, { path: "Dockerfile" }));
    expect(dockerHtml).toContain("text-[var(--palette-blue)]");
  });

  it("renders folder icons when folder is true", () => {
    const docsHtml = renderToStaticMarkup(createElement(FileBadge, { path: "docs", folder: true }));
    expect(docsHtml).toContain('data-part="file-badge"');
    expect(docsHtml).toContain("<svg");
    expect(docsHtml).not.toMatch(/#[0-9a-fA-F]{3,8}/);
  });
});

describe("FileBadge inside a session (FUG-261)", () => {
  const scope = { workspaceId: "ws-1", rootName: "main", open: () => undefined };
  const inSession = (props: Parameters<typeof FileBadge>[0]) =>
    renderToStaticMarkup(createElement(FileRefsContext, { value: scope }, createElement(FileBadge, props)));

  it("is one button while idle: no hover card, no context menu, nothing mounted for the overlays", () => {
    const html = inSession({ path: "cmd/fugue/main.go", lines: "12" });
    expect(html).toContain("<button");
    expect(html).toContain('data-interactive="true"');
    expect(html).not.toContain("data-slot");
    expect(html).not.toContain("file-ref-card");
  });

  it("stays a plain, non-interactive badge outside a session and for a deleted file", () => {
    expect(renderToStaticMarkup(createElement(FileBadge, { path: "a/b.go" }))).not.toContain("<button");
    expect(inSession({ path: "a/b.go", struck: true })).not.toContain("<button");
  });

  it("draws a reference the host said is missing as plain text with a hint, never a button", () => {
    markFileMissing(fileRefKey("ws-1", "main", "gone/file.go"));
    const html = inSession({ path: "gone/file.go", lines: "3" });
    expect(html).not.toContain("<button");
    expect(html).toContain('data-state="missing"');
    expect(html).toContain("file not found");
    expect(html).toContain("gone/file.go:3");
  });
});
