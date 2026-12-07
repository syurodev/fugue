import { describe, expect, it } from "vitest";
import { exportFileName } from "./memoryFiles";

describe("memory export file name (FUG-210)", () => {
  it("names the file after the workspace as a safe .md name", () => {
    expect(exportFileName("fugue")).toBe("memory-fugue.md");
    expect(exportFileName("My Project / v2")).toBe("memory-my-project-v2.md");
    expect(exportFileName("日本語")).toBe("memory-workspace.md");
  });
});
