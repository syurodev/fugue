import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FileTypeIcon, resolveFileIcon, resolveFileIconName } from "./FileTypeIcon";

describe("FileTypeIcon (vscode-symbols)", () => {
  it("resolves exact filenames before extensions", () => {
    expect(resolveFileIconName("go.mod")).toBe("go-mod");
    expect(resolveFileIconName("Dockerfile")).toBe("docker");
    expect(resolveFileIconName(".gitignore")).toBe("git");
  });

  it("resolves common extensions and extracts basenames across / and \\ separators", () => {
    expect(resolveFileIconName("desktop/src/composer/attachmentModel.ts")).toBe("ts");
    expect(resolveFileIconName("desktop\\src\\kit\\PromptComposer.tsx")).toBe("react-ts");
    expect(resolveFileIconName("cmd/fugue/main.go")).toBe("go");
    expect(resolveFileIconName("README.md")).toBe("markdown");
    expect(resolveFileIconName("package.json")).toBe("node");
    expect(resolveFileIconName("config.json")).toBe("brackets-yellow");
  });

  it("falls back to generic document or folder icons when unknown", () => {
    expect(resolveFileIconName("archive.unknownext")).toBe("document");
    expect(resolveFileIconName("docs", true)).toBe("folder-documents");
    expect(resolveFileIconName("custom-dir", true)).toBe("folder");
  });

  it("renders SVG glyph with theme palette color class and no raw hex", () => {
    const glyph = resolveFileIcon("attachmentModel.ts");
    expect(glyph.color).toBe("blue");
    const html = renderToStaticMarkup(createElement(FileTypeIcon, { name: "attachmentModel.ts", size: "sm" }));
    expect(html).toContain("<svg");
    expect(html).toContain("text-[var(--palette-blue)]");
    expect(html).not.toMatch(/#[0-9a-fA-F]{3,8}/);
  });
});
