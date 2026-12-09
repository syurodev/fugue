import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FileBadge, parseFileRef } from "./FileBadge";

describe("parseFileRef", () => {
  it("parses file paths with optional line or range", () => {
    expect(parseFileRef("desktop/src/kit/PromptComposer.tsx")).toEqual({ path: "desktop/src/kit/PromptComposer.tsx" });
    expect(parseFileRef("cmd/fugue/main.go:42")).toEqual({ path: "cmd/fugue/main.go", lines: "42" });
    expect(parseFileRef("FileBadge.tsx:10-25")).toEqual({ path: "FileBadge.tsx", lines: "10-25" });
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
