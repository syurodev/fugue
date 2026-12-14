import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it } from "vitest";
import { HostDataProvider } from "../data";
import { type DataLayer, startDataLayer } from "../data/testing/dataHarness";
import { SLOT_MODULES } from "../modules/registry";
import type { SlotKind } from "../slot";
import { SlotGrid } from "./SlotGrid";
import { createInitialSlotGrid } from "./slotGridModel";

// FUG-330: the slot header carries no kind badge. The kind is the icon's accessible name and tooltip instead.
const KINDS = Object.keys(SLOT_MODULES) as SlotKind[];
let layer: DataLayer;
beforeEach(async () => {
  layer = await startDataLayer();
});

function header(kind: SlotKind): string {
  const state = createInitialSlotGrid("1-up", [{ kind, title: `Title ${kind}` }]);
  const html = renderToStaticMarkup(
    createElement(
      HostDataProvider,
      { data: layer.data },
      createElement(SlotGrid, {
        state,
        sessions: [],
        shortcuts: { register: () => () => undefined } as never,
        dispatch: () => undefined,
        onNewWindow: () => undefined,
        onNewSession: () => undefined,
      }),
    ),
  );
  const start = html.indexOf('data-part="slot-header"');
  return html.slice(start, html.indexOf("</header>", start));
}

describe("slot header without a kind badge (FUG-330)", () => {
  for (const kind of KINDS) {
    it(`${kind}: no badge, the icon names the kind`, () => {
      const html = header(kind);
      expect(html).toContain(`data-part="slot-kind-icon" data-kind="${kind}"`);
      if (SLOT_MODULES[kind].titleNamesKind) {
        // The title already names the kind: a decorative icon, not announced twice.
        expect(html).not.toContain(`aria-label="${SLOT_MODULES[kind].label}"`);
        expect(html).not.toContain('role="img"');
      } else {
        expect(html).toContain(`aria-label="${SLOT_MODULES[kind].label}"`);
      }
      // The label is no visible header text: only the title (and the frame's buttons, which have none of it as text) shows.
      const text = html.replace(/<[^>]*>/g, "");
      expect(text).toContain(`Title ${kind}`);
      expect(text).not.toContain(SLOT_MODULES[kind].label);
    });
  }
});
