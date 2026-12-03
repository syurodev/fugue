import { describe, expect, it } from "vitest";
import { parseMessage } from "./messageText";

describe("channel message text (DA-E13)", () => {
  it("turns #n into a reference only as a word of its own", () => {
    expect(parseMessage("see #12, then (#3) but not a#4 or #0")).toEqual([
      { kind: "text", text: "see " },
      { kind: "ref", seq: 12 },
      { kind: "text", text: ", then (" },
      { kind: "ref", seq: 3 },
      { kind: "text", text: ") but not a#4 or #0" },
    ]);
  });

  it("splits inline code and fenced blocks and keeps references out of code", () => {
    expect(parseMessage("run `go test #5` now\n```go\nfmt.Println(#7)\n```\ndone #2")).toEqual([
      { kind: "text", text: "run " },
      { kind: "code", text: "go test #5" },
      { kind: "text", text: " now\n" },
      { kind: "fence", language: "go", text: "fmt.Println(#7)" },
      { kind: "text", text: "\ndone " },
      { kind: "ref", seq: 2 },
    ]);
  });

  it("draws markup, links and images as plain text", () => {
    const hostile = "<img src=x onerror=alert(1)> [click](https://evil.example) ![i](https://evil.example/p.png)";
    const segments = parseMessage(hostile);
    expect(segments.every((s) => s.kind === "text")).toBe(true);
    expect(segments.map((s) => (s.kind === "text" ? s.text : "")).join("")).toBe(hostile);
  });

  it("closes an unterminated fence at the end of the message", () => {
    expect(parseMessage("```\nopen")).toEqual([{ kind: "fence", language: "", text: "open" }]);
  });
});
