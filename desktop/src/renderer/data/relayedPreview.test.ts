import { describe, expect, it } from "vitest";
import { relayedInputPreview } from "./relayedPreview";

describe("relayedInputPreview", () => {
  it("extracts the command or the file path", () => {
    expect(relayedInputPreview('{"command":"git push origin main","description":"x"}')).toBe("git push origin main");
    expect(relayedInputPreview('{"file_path":"/w/a.ts","content":"x"}')).toBe("/w/a.ts");
    expect(relayedInputPreview('{"file_path":"/w/a.ts","command":"ls"}')).toBe("ls");
  });

  it("returns nothing when there is nothing clean to show", () => {
    for (const detail of ['{"pattern":"x"}', '{"command":""}', '{"command":["ls"]}', '["ls"]', "7", "null", '{"command":"ls"}\nTAIL', "not json", ""]) {
      expect(relayedInputPreview(detail)).toBeUndefined();
    }
  });
});
