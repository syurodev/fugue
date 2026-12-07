import { describe, expect, it } from "vitest";
import { isCodeChangeNotice, summarizeCodeChange } from "./codeChangeModel";
import { item } from "./fixtures";

const TEXT = "Opened pull request acme/widgets #42";

function change(link: string, extra: { locked?: boolean; code?: string } = {}) {
  return {
    ...item({ id: "n1", kind: "notice", sequence: 1, meta: { code: extra.code ?? "code_change_published", level: "info" }, view: { text: TEXT, link } }),
    contentLocked: extra.locked ?? false,
  };
}

describe("code change row model (FUG-217)", () => {
  it("recognizes only the code_change_published notice", () => {
    expect(isCodeChangeNotice(change(""))).toBe(true);
    expect(isCodeChangeNotice(change("", { code: "api_retry" }))).toBe(false);
  });

  it("offers the link only for a public https address", () => {
    expect(summarizeCodeChange(change("https://github.com/acme/widgets/pull/42"))).toEqual({ text: TEXT, href: "https://github.com/acme/widgets/pull/42" });
    for (const bad of [
      "javascript:alert(1)",
      "http://github.com/acme/widgets/pull/42",
      "https://user:pw@github.com/x",
      "https://localhost/x",
      "https://10.0.0.1/x",
      "file:///etc/passwd",
      "",
    ]) {
      expect(summarizeCodeChange(change(bad)).href, bad).toBeNull();
    }
  });

  it("shows a generic label with no link while the vault is locked", () => {
    expect(summarizeCodeChange(change("https://github.com/acme/widgets/pull/42", { locked: true }))).toEqual({ text: "Code change published", href: null });
  });
});
