// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import type { ApiWarnPromptVM } from "../../../data";
import { WarnDialog } from "./ConfirmDialogs";

let host: HTMLElement | undefined;
afterEach(() => {
  host?.remove();
  host = undefined;
});

const prompt: ApiWarnPromptVM = {
  method: "PO‮ST",
  displayUrl: "https://api.example.internal/​v1\u0007/users\r",
  envName: "pr​od",
  envLabel: "prod‮​\u0007\r",
  warnings: [{ code: "prod_write", message: "", canDisable: true }],
  token: "t",
};

describe("WarnDialog hidden characters (L7)", () => {
  it("shows a control or bidi character in the method, URL, environment and label as <U+XXXX>, in every one of them", async () => {
    host = document.createElement("div");
    document.body.append(host);
    await act(async () => {
      createRoot(host as HTMLElement).render(<WarnDialog prompt={prompt} onConfirm={() => undefined} onCancel={() => undefined} />);
    });
    const text = document.body.querySelector('[data-part="api-warn"]')?.textContent ?? "";
    for (const raw of ["‮", "​", "\u0007", "\r"]) expect(text).not.toContain(raw);
    expect(text).toContain("<U+202E>");
    expect(text).toContain("<U+200B>");
    expect(text).toContain("<U+0007>");
    expect(text).toContain("<U+000D>");
    expect(document.body.querySelectorAll('[data-part="api-warn"] [data-flagged="true"]').length).toBeGreaterThanOrEqual(4);
  });
});
