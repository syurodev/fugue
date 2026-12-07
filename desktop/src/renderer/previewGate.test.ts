import { describe, expect, it } from "vitest";
import { type PreviewKind, selectPreview } from "./previewGate";

const ALL_PREVIEWS: readonly PreviewKind[] = [
  "showcase",
  "session-preview",
  "app-frame",
  "app-host",
  "inbox-preview",
  "vault-preview",
  "workspace-preview",
  "accounts-preview",
  "failure-preview",
  "team-preview",
  "memory-preview",
];

describe("previewGate", () => {
  it.each(ALL_PREVIEWS)("ignores ?%s on the production app:// protocol", (kind) => {
    expect(selectPreview({ protocol: "app:", search: `?${kind}` })).toBeNull();
  });

  it.each(ALL_PREVIEWS)("selects ?%s over http://", (kind) => {
    expect(selectPreview({ protocol: "http:", search: `?${kind}&theme=dark` })).toBe(kind);
  });

  it("returns null when no preview query param is present", () => {
    expect(selectPreview({ protocol: "http:", search: "" })).toBeNull();
  });
});
