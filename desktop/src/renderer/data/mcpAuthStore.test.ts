import { afterEach, describe, expect, it } from "vitest";
import { clearMcpAuthFlow, clearMcpAuthFlowsForSession, getMcpAuthFlow, resetMcpAuthFlows, setMcpAuthCallback, startMcpAuthFlow } from "./mcpAuthStore";

const RESULT = { authUrl: "https://example.com/auth", callbackExpected: true };

afterEach(resetMcpAuthFlows);

describe("mcp auth flow store", () => {
  it("keeps the URL and pasted callback per session and server", () => {
    startMcpAuthFlow("s1", "github", RESULT);
    setMcpAuthCallback("s1", "github", "https://localhost/cb?code=x");
    expect(getMcpAuthFlow("s1", "github")).toEqual({ result: RESULT, callbackUrl: "https://localhost/cb?code=x" });
    expect(getMcpAuthFlow("s2", "github")).toBeUndefined();
    expect(getMcpAuthFlow("s1", "other")).toBeUndefined();
  });

  it("starting again resets the pasted callback", () => {
    startMcpAuthFlow("s1", "github", RESULT);
    setMcpAuthCallback("s1", "github", "pasted");
    startMcpAuthFlow("s1", "github", RESULT);
    expect(getMcpAuthFlow("s1", "github")?.callbackUrl).toBe("");
  });

  it("ignores a callback for a flow that was never started", () => {
    setMcpAuthCallback("s1", "github", "pasted");
    expect(getMcpAuthFlow("s1", "github")).toBeUndefined();
  });

  it("clears only the named flow", () => {
    startMcpAuthFlow("s1", "github", RESULT);
    startMcpAuthFlow("s1", "linear", RESULT);
    clearMcpAuthFlow("s1", "github");
    expect(getMcpAuthFlow("s1", "github")).toBeUndefined();
    expect(getMcpAuthFlow("s1", "linear")).toBeDefined();
  });

  it("drops every flow of an ended session and leaves other sessions alone", () => {
    startMcpAuthFlow("s1", "github", RESULT);
    startMcpAuthFlow("s1", "linear", RESULT);
    startMcpAuthFlow("s10", "github", RESULT);
    clearMcpAuthFlowsForSession("s1");
    expect(getMcpAuthFlow("s1", "github")).toBeUndefined();
    expect(getMcpAuthFlow("s1", "linear")).toBeUndefined();
    expect(getMcpAuthFlow("s10", "github")).toBeDefined();
  });
});
