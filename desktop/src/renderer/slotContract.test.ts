import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it } from "vitest";
import type { SlotChrome } from "../kit";
import { HostDataProvider } from "./data";
import { type DataLayer, startDataLayer } from "./data/testing/dataHarness";
import { SLOT_MODULES } from "./modules/registry";
import { type SlotActions, SlotActionsProvider, SlotChromeProvider, type SlotKind, type SlotPane } from "./slot";

const KINDS = Object.keys(SLOT_MODULES) as SlotKind[];
let layer: DataLayer;

beforeEach(async () => {
  layer = await startDataLayer();
});

const actions: SlotActions = {
  openInThisSlot: () => undefined,
  openInNewSlot: () => undefined,
  close: () => undefined,
  canClose: true,
  openLatestSession: null,
  newSession: () => undefined,
};

function render(kind: SlotKind): string {
  const module = SLOT_MODULES[kind];
  const pane: SlotPane = { id: "slot-x", kind, title: `Title ${kind}` };
  const chrome: SlotChrome = {
    ariaLabel: `${pane.title} slot`,
    testId: "slot-slot-x",
    active: true,
    onActivate: () => undefined,
    icon: createElement(module.icon, { className: "icon" }),
    title: pane.title,
    actions: createElement("span", { "data-part": "frame-actions" }, "frame buttons"),
  };
  const slot = createElement(SlotChromeProvider, { chrome }, createElement(module.Slot, { pane }));
  const wrapped = createElement(SlotActionsProvider, { actions }, slot);
  return renderToStaticMarkup(createElement(HostDataProvider, { data: layer.data }, wrapped));
}

describe("slot module contract", () => {
  it("registers one module per slot kind, keyed by its own kind", () => {
    expect(KINDS.sort()).toEqual([
      "accounts",
      "api",
      "database",
      "empty",
      "file",
      "inbox",
      "memory",
      "session",
      "settings",
      "ssh",
      "subagents",
      "tasks",
      "vault",
      "workitems",
    ]);
    for (const kind of KINDS) {
      expect(SLOT_MODULES[kind].kind).toBe(kind);
      expect(SLOT_MODULES[kind].label.length).toBeGreaterThan(0);
    }
  });

  for (const kind of KINDS) {
    it(`${kind}: renders exactly one slot-container with the frame header and an h2 title`, () => {
      const html = render(kind);
      expect(html.match(/data-part="slot-container"/g)).toHaveLength(1);
      expect(html.startsWith("<section")).toBe(true);
      const header = html.match(/<header data-part="slot-header"[^>]*>([\s\S]*?)<\/header>/);
      expect(header).not.toBeNull();
      expect(header?.[1]).toMatch(/<h2[^>]*>Title /);
      expect(header?.[1]).toContain("frame buttons");
      expect(html).toContain('data-slot-active="true"');
      expect(html).not.toMatch(/<(main|nav|aside)\b/);
    });
  }
});
