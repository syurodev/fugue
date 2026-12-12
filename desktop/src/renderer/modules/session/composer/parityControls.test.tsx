// @vitest-environment happy-dom
import { act, type ReactElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ContextUsagePill, contextPercent, formatTokenCount } from "./ContextUsagePill";
import { McpStatusChip } from "./McpStatusChip";
import { ModelChip } from "./ModelChip";

// React only batches `act` updates when the environment says it supports them.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];

function mount(el: ReactElement): HTMLElement {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => {
    root.render(el);
  });
  mounted.push({ root, host });
  return host;
}

// The rolling-number element carries its layout rules in a <style> child; textContent would include that CSS.
function visibleText(el: HTMLElement): string {
  const copy = el.cloneNode(true) as HTMLElement;
  for (const style of copy.querySelectorAll("style")) style.remove();
  return copy.textContent ?? "";
}

afterEach(() => {
  while (mounted.length > 0) {
    const entry = mounted.pop();
    if (!entry) continue;
    act(() => {
      entry.root.unmount();
    });
    entry.host.remove();
  }
});

describe("ContextUsagePill helpers", () => {
  it("formats token counts compactly", () => {
    expect(formatTokenCount(0)).toBe("0");
    expect(formatTokenCount(850)).toBe("850");
    expect(formatTokenCount(84000)).toBe("84k");
    expect(formatTokenCount(1_250_000)).toBe("1.3M");
  });

  it("computes percentage from response or token ratio", () => {
    expect(contextPercent(undefined)).toBe(0);
    expect(
      contextPercent({
        model: "claude-sonnet-4-6",
        usedTokens: 84000,
        windowTokens: 200000,
        percentage: 42,
        categories: [],
        autoCompactEnabled: false,
        autoCompactAt: 0,
      }),
    ).toBe(42);
    expect(
      contextPercent({
        model: "claude-sonnet-4-6",
        usedTokens: 100000,
        windowTokens: 200000,
        percentage: 0,
        categories: [],
        autoCompactEnabled: false,
        autoCompactAt: 0,
      }),
    ).toBe(50);
  });
});

describe("ContextUsagePill component", () => {
  it("renders percentage pill and expands popover with segmented Progress breakdown", () => {
    const onRefresh = vi.fn();
    mount(
      <ContextUsagePill
        usage={{
          model: "claude-sonnet-4-6",
          usedTokens: 84000,
          windowTokens: 200000,
          percentage: 42,
          categories: [
            { name: "System prompt", tokens: 12000, deferred: false },
            { name: "MCP tools", tokens: 8000, deferred: true },
          ],
          autoCompactEnabled: true,
          autoCompactAt: 160000,
        }}
        isLoading={false}
        error={null}
        onRefresh={onRefresh}
      />,
    );

    const trigger = document.querySelector<HTMLButtonElement>('[data-part="context-usage-pill"]');
    expect(trigger?.getAttribute("aria-label")).toBe("Context usage 42%");
    expect(trigger?.querySelector("svg circle")).not.toBeNull();
    act(() => {
      trigger?.click();
    });
    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(document.body.textContent).toContain("Context window");
    expect(document.body.textContent).toContain("System prompt");
    expect(document.body.textContent).toContain("deferred");
    expect(document.querySelector('[role="progressbar"][aria-label="Context window usage"]')).not.toBeNull();
    expect(visibleText(document.body)).toContain("Auto-compact at 160k tokens");
  });
});

describe("McpStatusChip component", () => {
  it("renders connected/total count, toggles, reconnects, and submits OAuth callback", async () => {
    const onRefresh = vi.fn();
    const onToggle = vi.fn();
    const onReconnect = vi.fn();
    const onAuthenticate = vi.fn().mockResolvedValue({
      authUrl: "https://example.com/oauth/authorize",
      callbackExpected: true,
    });
    const onSubmitOAuthCallback = vi.fn().mockResolvedValue(undefined);

    mount(
      <McpStatusChip
        sessionId="s-parity"
        servers={[
          { name: "filesystem", status: "connected" },
          { name: "github", status: "needs-auth" },
        ]}
        isLoading={false}
        disabled={false}
        error={null}
        onRefresh={onRefresh}
        onToggle={onToggle}
        onReconnect={onReconnect}
        onAuthenticate={onAuthenticate}
        onSubmitOAuthCallback={onSubmitOAuthCallback}
      />,
    );

    const trigger = document.querySelector<HTMLButtonElement>('[data-part="mcp-status-chip"]');
    expect(trigger?.textContent).toContain("1/2");
    act(() => {
      trigger?.click();
    });
    expect(onRefresh).toHaveBeenCalledTimes(1);

    expect(trigger?.getAttribute("aria-label")).toBe("MCP servers: 1 of 2 connected, 1 needs attention");

    const toggle = document.querySelector<HTMLElement>('[aria-label="Enable filesystem"]');
    act(() => {
      toggle?.click();
    });
    expect(onToggle).toHaveBeenCalledWith("filesystem", false);

    // Reconnect lives in the row menu of a connected server, not as a button on every row.
    expect(document.querySelector('button[aria-label="Reconnect filesystem"]')).toBeNull();
    expect(document.querySelector('button[aria-label="More actions for filesystem"]')).not.toBeNull();
    expect(onReconnect).not.toHaveBeenCalled();

    const signIn = document.querySelector<HTMLButtonElement>('button[aria-label="Sign in to github"]');
    await act(async () => {
      signIn?.click();
    });
    expect(onAuthenticate).toHaveBeenCalledWith("github");

    const input = document.querySelector<HTMLInputElement>('input[aria-label="OAuth callback URL for github"]');
    expect(input).not.toBeNull();
    if (input) {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
      act(() => {
        setter?.call(input, "https://example.com/cb?code=secret");
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
    }
    const submit = Array.from(document.querySelectorAll("button")).find((b) => b.textContent?.trim() === "Submit");
    await act(async () => {
      submit?.click();
    });
    expect(onSubmitOAuthCallback).toHaveBeenCalledWith("github", "https://example.com/cb?code=secret");
  });
});

describe("ModelChip effortReadOnly", () => {
  it("shows effort in chip label while hiding live effort picker when effortReadOnly is true", () => {
    mount(
      <ModelChip
        effortReadOnly
        hasEffort
        choice={{
          vendor: "claude",
          model: "claude-sonnet-4-6",
          effort: "high",
          permissionMode: "",
          workspaceId: "ws1",
          rootName: "main",
        }}
        inputs={[
          {
            vendor: "claude",
            probe: {
              vendor: "claude",
              outcome: "ok",
              login: "logged_in",
              version: "1.0",
              capability: {
                effort: true,
                steer: false,
                modelList: true,
                imageInput: false,
                fileInput: false,
                permissionModeSwitch: "immediate",
                permissionModeOptions: [],
                liveModelSwitch: true,
                contextUsage: true,
                liveMcpControl: true,
                backgroundTaskControl: true,
              },
            },
            models: {
              models: [{ id: "claude-opus-4-7", label: "claude-opus-4-7", isDefault: false, efforts: [], effortsKnown: false }],
              unavailableReason: "",
              refreshing: false,
            },
            loading: false,
          },
        ]}
        recent={[]}
        onOpenChange={() => undefined}
        onPick={() => undefined}
        onEffort={() => undefined}
      />,
    );

    const trigger = Array.from(document.querySelectorAll("button")).find((b) => b.textContent?.includes("claude-sonnet-4-6"));
    expect(trigger?.textContent).toContain("high");
    act(() => {
      trigger?.click();
    });
    expect(document.querySelector('fieldset[aria-label="Effort"]')).toBeNull();
  });
});
