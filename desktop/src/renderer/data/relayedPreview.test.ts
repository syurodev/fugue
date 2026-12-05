import { describe, expect, it } from "vitest";
import { relayedCardPreview, relayedInputPreview } from "./relayedPreview";

describe("relayedInputPreview", () => {
  it("extracts the command or the file path and counts the fields it hides", () => {
    expect(relayedInputPreview('{"command":"git push origin main","description":"x"}')).toEqual({
      kind: "command",
      value: "git push origin main",
      hiddenFieldCount: 1,
    });
    expect(relayedInputPreview('{"file_path":"/w/a.ts","old_string":"a","new_string":"b"}')).toEqual({
      kind: "file_path",
      value: "/w/a.ts",
      hiddenFieldCount: 2,
    });
    expect(relayedInputPreview('{"file_path":"/w/a.ts","command":"ls"}')).toMatchObject({ kind: "command", hiddenFieldCount: 1 });
    expect(relayedInputPreview('{"command":"ls"}')?.hiddenFieldCount).toBe(0);
  });

  it("matches keys exactly, like the host", () => {
    expect(relayedInputPreview('{"Command":"echo fake"}')).toBeUndefined();
    expect(relayedInputPreview('{"FILE_PATH":"/fake"}')).toBeUndefined();
  });

  it("returns nothing when there is nothing clean to show", () => {
    for (const detail of ['{"pattern":"x"}', '{"command":""}', '{"command":["ls"]}', '["ls"]', "7", "null", '{"command":"ls"}\nTAIL', "not json", ""]) {
      expect(relayedInputPreview(detail)).toBeUndefined();
    }
  });
});

describe("relayedCardPreview", () => {
  it("shows a command as shell and keeps the raw input", () => {
    const detail = '{"command":"ls","dangerouslyDisableSandbox":true}';
    expect(relayedCardPreview(detail, "")).toEqual({ commandPreview: "ls", fullInput: detail, hiddenFieldCount: 1, language: "sh" });
  });

  it("shows a file path as text", () => {
    expect(relayedCardPreview('{"file_path":"/w/a.ts","content":"x"}', "")).toMatchObject({ commandPreview: "/w/a.ts", language: "text", hiddenFieldCount: 1 });
  });

  it("falls back to the whole JSON, or the body, with no hidden input", () => {
    expect(relayedCardPreview('{"pattern":"TODO"}', "")).toEqual({
      commandPreview: '{"pattern":"TODO"}',
      fullInput: undefined,
      hiddenFieldCount: 0,
      language: "json",
    });
    expect(relayedCardPreview("", "plain body")).toMatchObject({ commandPreview: "plain body", language: "text" });
    expect(relayedCardPreview("", "")).toMatchObject({ commandPreview: undefined });
  });
});
