import type { ToolResultContext, ToolResultPriority, ToolResultRegistry, ToolResultRenderer } from "./types";

const PRIORITY_RANK: Record<ToolResultPriority, number> = {
  module: 0,
  structured: 1,
  text: 2,
  raw: 3,
};

interface RegisteredEntry {
  readonly renderer: ToolResultRenderer;
  readonly seq: number;
}

function compareEntries(a: RegisteredEntry, b: RegisteredEntry): number {
  const rankDiff = PRIORITY_RANK[a.renderer.priority] - PRIORITY_RANK[b.renderer.priority];
  if (rankDiff !== 0) return rankDiff;
  const orderDiff = (a.renderer.order ?? 0) - (b.renderer.order ?? 0);
  if (orderDiff !== 0) return orderDiff;
  return a.seq - b.seq;
}

/**
 * Creates a deterministic `ToolResultRegistry`.
 * Renderers resolve in `module > structured > text > raw` order,
 * breaking ties by ascending numeric `order` (default `0`), then registration order.
 */
export function createToolResultRegistry(): ToolResultRegistry {
  const entries: RegisteredEntry[] = [];
  let nextSeq = 0;

  return {
    register(renderer: ToolResultRenderer): void {
      const existingIndex = entries.findIndex((entry) => entry.renderer.id === renderer.id);
      const entry: RegisteredEntry = { renderer, seq: nextSeq++ };
      if (existingIndex >= 0) {
        entries[existingIndex] = entry;
      } else {
        entries.push(entry);
      }
      entries.sort(compareEntries);
    },

    resolve(ctx: ToolResultContext): ToolResultRenderer | null {
      for (const entry of entries) {
        if (entry.renderer.match(ctx)) {
          return entry.renderer;
        }
      }
      return null;
    },

    list(): readonly ToolResultRenderer[] {
      return entries.map((entry) => entry.renderer);
    },
  };
}
