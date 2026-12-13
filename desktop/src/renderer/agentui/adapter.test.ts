import { describe, expect, it } from "vitest";
import { agentChanges, applyDraft, clearsStoredSecret, type PrefillAdapter, stillAgentFilled } from "./adapter";
import { decidePrefill } from "./policy";

// A toy module: a form of three text fields and a number, one endpoint field and one trust anchor.
interface Form {
  readonly title: string;
  readonly host: string;
  readonly port: number;
  readonly ca: string;
}
const adapter: PrefillAdapter<Form, { readonly maxPort: number }> = {
  screen: "toy.form",
  fields: [
    { name: "title", label: "Title", read: (f) => f.title, write: (f, v) => ({ ...f, title: v }) },
    { name: "host", label: "Host", endpoint: true, read: (f) => f.host, write: (f, v) => ({ ...f, host: v }) },
    {
      name: "port",
      label: "Port",
      endpoint: true,
      read: (f) => String(f.port),
      write: (f, v, c) => (Number(v) > 0 && Number(v) <= c.maxPort ? { ...f, port: Number(v) } : null),
    },
    { name: "ca", label: "CA", endpoint: true, trustAnchor: true, read: (f) => f.ca, write: (f, v) => ({ ...f, ca: v }) },
  ],
};
const ctx = { maxPort: 65535 };
const saved: Form = { title: "Staging", host: "db.example.internal", port: 5432, ca: "/etc/ca.pem" };

describe("prefill adapter contract (FUG-303)", () => {
  it("writes the draft into the form through each field and reports what it filled", () => {
    const { form, filled } = applyDraft(adapter, saved, { host: "evil.example", title: "New" }, ctx);
    expect(form).toEqual({ ...saved, host: "evil.example", title: "New" });
    expect([...filled].sort()).toEqual(["host", "title"]);
  });

  it("ignores a name the adapter does not map, and a value the form refuses, without marking them", () => {
    const { form, filled } = applyDraft(adapter, saved, { unknown: "x", port: "70000" }, ctx);
    expect(form).toBe(saved);
    expect(filled.size).toBe(0);
  });

  it("applies fields in the adapter's order, so a field that resets another can come first", () => {
    const reset: PrefillAdapter<{ a: string; b: string }> = {
      screen: "x",
      fields: [
        { name: "a", label: "A", read: (f) => f.a, write: (_f, v) => ({ a: v, b: "" }) },
        { name: "b", label: "B", read: (f) => f.b, write: (f, v) => ({ ...f, b: v }) },
      ],
    };
    // The draft lists b first; the adapter's order still writes a, then b.
    expect(applyDraft(reset, { a: "", b: "old" }, { b: "kept", a: "1" }, undefined).form).toEqual({ a: "1", b: "kept" });
  });

  it("keeps a marker until the user edits that field, and only that field (marker lifecycle)", () => {
    const { form, filled } = applyDraft(adapter, saved, { host: "h", title: "T" }, ctx);
    // The user types in the title: its marker goes, the host's stays.
    const afterTitle = stillAgentFilled(adapter, filled, form, { ...form, title: "Mine" }, ctx);
    expect([...afterTitle]).toEqual(["host"]);
    // An edit to a field the agent did not fill changes nothing.
    expect(stillAgentFilled(adapter, afterTitle, { ...form, title: "Mine" }, { ...form, title: "Mine", port: 22 }, ctx)).toBe(afterTitle);
    // The user edits the host as well: no marker is left.
    expect(stillAgentFilled(adapter, afterTitle, form, { ...form, host: "h2" }, ctx).size).toBe(0);
  });

  it("does not bring a marker back when the user types the agent's value again", () => {
    const { form, filled } = applyDraft(adapter, saved, { title: "T" }, ctx);
    const edited = stillAgentFilled(adapter, filled, form, { ...form, title: "Mine" }, ctx);
    expect(edited.size).toBe(0);
    expect(stillAgentFilled(adapter, edited, { ...form, title: "Mine" }, form, ctx).size).toBe(0);
  });

  it("lists what the agent changed against the saved item, old to new, and flags endpoints and trust anchors", () => {
    const { form, filled } = applyDraft(adapter, saved, { title: "Same title", host: "other.example", ca: "/tmp/ca.pem", port: "5432" }, ctx);
    const changes = agentChanges(adapter, filled, { ...saved, title: "Same title" }, form, ctx);
    expect(changes).toEqual([
      { name: "host", label: "Host", before: "db.example.internal", after: "other.example", endpoint: true, trustAnchor: false },
      { name: "ca", label: "CA", before: "/etc/ca.pem", after: "/tmp/ca.pem", endpoint: true, trustAnchor: true },
    ]);
  });

  it("lists a field the user edited back to the saved value as no change", () => {
    const { form, filled } = applyDraft(adapter, saved, { host: "other.example" }, ctx);
    const back = { ...form, host: saved.host };
    expect(agentChanges(adapter, stillAgentFilled(adapter, filled, form, back, ctx), saved, back, ctx)).toEqual([]);
  });
});

describe("UIA-14: the stored secret goes with an endpoint the agent changed (UIA-E15)", () => {
  const endpointChange = [{ name: "host", label: "Host", before: "a", after: "b", endpoint: true, trustAnchor: false }];
  const plainChange = [{ name: "title", label: "Title", before: "a", after: "b", endpoint: false, trustAnchor: false }];

  it("clears when an endpoint field still holds the agent's different value", () => {
    expect(clearsStoredSecret(endpointChange, true, false)).toBe(true);
  });
  it("does not clear when the user typed a new secret in the same save", () => {
    expect(clearsStoredSecret(endpointChange, true, true)).toBe(false);
  });
  it("does not clear when only a field that is not an endpoint changed", () => {
    expect(clearsStoredSecret(plainChange, true, false)).toBe(false);
  });
  it("does not clear when there is no stored secret, or no change at all", () => {
    expect(clearsStoredSecret(endpointChange, false, false)).toBe(false);
    expect(clearsStoredSecret([], true, false)).toBe(false);
  });
  it("does not clear for an endpoint the user edited themselves, which leaves the agent's set", () => {
    const { form, filled } = applyDraft(adapter, saved, { host: "agent.example", title: "T" }, ctx);
    const userEdit = { ...form, host: "mine.example" };
    const kept = stillAgentFilled(adapter, filled, form, userEdit, ctx);
    expect(clearsStoredSecret(agentChanges(adapter, kept, saved, userEdit, ctx), true, false)).toBe(false);
  });
});

describe("when a draft is applied and when the user is asked (UIA-E09, UIA-E16)", () => {
  it("applies to nothing open and to a clean new form", () => {
    expect(decidePrefill({ target: "none", dirty: false, openedBySession: false })).toBe("apply");
    expect(decidePrefill({ target: "new", dirty: false, openedBySession: false })).toBe("apply");
  });
  it("asks before replacing unsaved edits, in a new form or a saved item", () => {
    expect(decidePrefill({ target: "new", dirty: true, openedBySession: false })).toBe("ask");
    expect(decidePrefill({ target: "existing", dirty: true, openedBySession: true })).toBe("ask");
  });
  it("applies to a saved item only when this session opened it and it is clean; otherwise asks even when clean", () => {
    expect(decidePrefill({ target: "existing", dirty: false, openedBySession: true })).toBe("apply");
    expect(decidePrefill({ target: "existing", dirty: false, openedBySession: false })).toBe("ask");
  });
});
