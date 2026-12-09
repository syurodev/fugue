import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { extractClipboardFiles, hasDraggedFiles, isSubmitKey, PromptComposer, shouldEscStopStreaming } from "./PromptComposer";

const key = (over: Partial<{ key: string; shiftKey: boolean; keyCode: number; isComposing: boolean }> = {}) => ({
  key: "Enter",
  shiftKey: false,
  keyCode: 13,
  nativeEvent: { isComposing: over.isComposing ?? false },
  ...Object.fromEntries(Object.entries(over).filter(([k]) => k !== "isComposing")),
});

describe("prompt composer Enter", () => {
  it("sends on Enter", () => {
    expect(isSubmitKey(key())).toBe(true);
  });
  it("adds a line on Shift+Enter", () => {
    expect(isSubmitKey(key({ shiftKey: true }))).toBe(false);
  });
  it("sends nothing while an IME composes, by isComposing or by keyCode 229 (Telex, IBus)", () => {
    expect(isSubmitKey(key({ isComposing: true }))).toBe(false);
    expect(isSubmitKey(key({ keyCode: 229 }))).toBe(false);
  });
  it("ignores other keys", () => {
    expect(isSubmitKey(key({ key: "a" }))).toBe(false);
  });
});

describe("prompt composer drag and paste helpers", () => {
  it("extracts only file items from clipboard data", () => {
    const img = new File(["png"], "shot.png", { type: "image/png" });
    const items = [
      { kind: "string", getAsFile: () => null },
      { kind: "file", getAsFile: () => img },
    ] as unknown as DataTransferItemList;
    expect(extractClipboardFiles({ items })).toEqual([img]);
    expect(extractClipboardFiles(null)).toEqual([]);
  });

  it("detects dragged files via DataTransfer types", () => {
    expect(hasDraggedFiles({ types: ["text/plain", "Files"] })).toBe(true);
    expect(hasDraggedFiles({ types: ["text/plain"] })).toBe(false);
    expect(hasDraggedFiles(null)).toBe(false);
  });
});

describe("prompt composer Apple HIG morphing action & Symbols file icons", () => {
  it("renders a single Stop button when streaming with empty draft, morphing to Send/Steer when text is typed", () => {
    const base = {
      onValueChange: () => undefined,
      onSubmit: () => undefined,
      streaming: true,
      canSubmitWhileStreaming: true,
      streamingSubmitLabel: "Steer response (Enter)",
    };

    const emptyHtml = renderToStaticMarkup(createElement(PromptComposer, { ...base, value: "" }));
    expect(emptyHtml).toContain('aria-label="Stop response"');
    expect(emptyHtml).not.toContain('aria-label="Steer response (Enter)"');

    const typedHtml = renderToStaticMarkup(createElement(PromptComposer, { ...base, value: "check tests" }));
    expect(typedHtml).toContain('aria-label="Steer response (Enter)"');
    expect(typedHtml).not.toContain('aria-label="Stop response"');
  });

  it("renders vscode-symbols FileTypeIcon for non-image attachments", () => {
    const html = renderToStaticMarkup(
      createElement(PromptComposer, {
        value: "",
        onValueChange: () => undefined,
        onSubmit: () => undefined,
        attachments: [{ id: "1", label: "attachmentModel.ts", sizeLabel: "24 B" }],
      }),
    );
    expect(html).toContain('data-part="composer-attachments"');
    expect(html).toContain("text-[var(--palette-blue)]");
  });

  it("stops streaming on Escape unless IME is composing or selection bubble is open", () => {
    expect(shouldEscStopStreaming({ key: "Escape", isComposing: false, keyCode: 27, hasSelection: false, streaming: true })).toBe(true);
    expect(shouldEscStopStreaming({ key: "Escape", isComposing: false, keyCode: 27, hasSelection: true, streaming: true })).toBe(false);
    expect(shouldEscStopStreaming({ key: "Escape", isComposing: true, keyCode: 27, hasSelection: false, streaming: true })).toBe(false);
    expect(shouldEscStopStreaming({ key: "Escape", isComposing: false, keyCode: 229, hasSelection: false, streaming: true })).toBe(false);
    expect(shouldEscStopStreaming({ key: "Escape", isComposing: false, keyCode: 27, hasSelection: false, streaming: false })).toBe(false);
  });
});
