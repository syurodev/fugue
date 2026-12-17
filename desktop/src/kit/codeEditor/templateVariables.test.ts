// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import { tooltipDom } from "./templateVariables";

describe("the hover card of a reference", () => {
  it("shows the owner's words for a plain variable and no lock", () => {
    const dom = tooltipDom({ tone: "plain", hover: "base_url = https://x" });
    expect(dom.textContent).toBe("base_url = https://x");
    expect(dom.querySelector("svg")).toBeNull();
  });

  it("puts a lock before the name of a secret variable, and the name is all it says", () => {
    const dom = tooltipDom({ tone: "secret", hover: "api_token" });
    expect(dom.querySelector("svg.cm-tpl-lock")?.getAttribute("aria-hidden")).toBe("true");
    expect(dom.textContent).toBe("api_token");
    expect(dom.dataset.tone).toBe("secret");
  });
});
