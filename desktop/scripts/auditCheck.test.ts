import fs from "node:fs";
import { describe, expect, it } from "vitest";
import { type AllowEntry, evaluate, parseAllowlist, parseAudit } from "./auditCheck";

// Recorded `bun audit --json` output of desktop/bun.lock: before has cross-spawn 7.0.6 (one critical, two high)
// and tar 7.5.23; after is the lockfile with cross-spawn 7.1.1.
const before = fs.readFileSync(new URL("./fixtures/audit-before.json", import.meta.url), "utf8");
const after = fs.readFileSync(new URL("./fixtures/audit-after.json", import.meta.url), "utf8");
const TODAY = "2026-12-13";

function entry(id: string, pkg: string, expires = "2027-03-13"): AllowEntry {
  return { id, package: pkg, reason: "reviewed, build-time only dependency", expires };
}

describe("parseAudit", () => {
  it("keeps only high and critical advisories and reads the GHSA id from the url", () => {
    const got = parseAudit(before);
    expect(got.filter((a) => a.package === "cross-spawn").map((a) => a.id)).toEqual(["GHSA-ghv9-86vm-4v8m", "GHSA-m6qr-m48x-3xhh", "GHSA-w3gc-668g-rf8f"]);
    expect(got.some((a) => a.package === "katex" || a.package === "glob" || a.package === "minimatch")).toBe(false);
    expect(got.every((a) => a.severity === "high" || a.severity === "critical")).toBe(true);
  });

  it("rejects output that is not the package map", () => {
    expect(() => parseAudit("error: missing lockfile")).toThrow("did not print JSON");
    expect(() => parseAudit("[]")).toThrow("not a package map");
    expect(() => parseAudit('{"tar":[{"url":"https://example.test/x","severity":"high","title":"t"}]}')).toThrow("without a GHSA id");
  });
});

describe("parseAllowlist", () => {
  const good = { id: "GHSA-ghv9-86vm-4v8m", package: "cross-spawn", reason: "a real reason that explains it", expires: "2027-03-13" };

  it("reads a valid entry", () => {
    expect(parseAllowlist(JSON.stringify({ entries: [good] }))).toEqual([good]);
  });

  it.each([
    [{ ...good, id: "not-an-id" }, "GHSA advisory id"],
    [{ ...good, package: "" }, "needs a package"],
    [{ ...good, reason: "todo" }, "real reason"],
    [{ ...good, expires: "next year" }, "expiry date"],
    [{ ...good, expires: "2027-13-40" }, "expiry date"],
  ])("rejects %j", (bad, message) => {
    expect(() => parseAllowlist(JSON.stringify({ entries: [bad] }))).toThrow(message);
  });

  it("rejects a duplicate entry", () => {
    expect(() => parseAllowlist(JSON.stringify({ entries: [good, good] }))).toThrow("appears twice");
  });
});

describe("evaluate", () => {
  const advisories = parseAudit(before);
  const everyEntry = advisories.map((a) => entry(a.id, a.package));

  it("fails on a high or critical advisory with no entry", () => {
    const problems = evaluate(advisories, [], TODAY);
    expect(problems).toHaveLength(advisories.length);
    expect(problems[0]).toContain("is not allowlisted");
  });

  it("passes when every advisory has an unexpired entry", () => {
    expect(evaluate(advisories, everyEntry, TODAY)).toEqual([]);
  });

  it("passes on the day of expiry and fails the day after", () => {
    const onDay = everyEntry.map((e) => ({ ...e, expires: TODAY }));
    expect(evaluate(advisories, onDay, TODAY)).toEqual([]);
    const lapsed = everyEntry.map((e) => ({ ...e, expires: "2026-12-12" }));
    const problems = evaluate(advisories, lapsed, TODAY);
    expect(problems).toHaveLength(advisories.length);
    expect(problems[0]).toContain("expired on 2026-12-12");
  });

  it("fails on an entry that matches no advisory", () => {
    const problems = evaluate(parseAudit(after), [...everyEntry], TODAY);
    // The tar entries still match; only the three cross-spawn ones went stale.
    expect(problems).toHaveLength(3);
    expect(problems.every((p) => p.includes("cross-spawn") && p.includes("matches no high or critical advisory"))).toBe(true);
  });

  it("does not let an entry for one package cover the same id in another", () => {
    const [first] = advisories;
    if (!first) throw new Error("fixture has no advisory");
    const wrongPackage = [entry(first.id, "other-package")];
    const problems = evaluate([first], wrongPackage, TODAY);
    expect(problems).toHaveLength(2);
  });

  it("passes the current lockfile against the committed allowlist", () => {
    const allowlist = parseAllowlist(fs.readFileSync(new URL("../audit-allowlist.json", import.meta.url), "utf8"));
    expect(evaluate(parseAudit(after), allowlist, TODAY)).toEqual([]);
  });
});
