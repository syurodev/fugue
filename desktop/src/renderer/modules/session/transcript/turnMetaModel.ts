// The quiet footer of a completed assistant turn (FUG-201): "model · 12s · 1.2k tokens". Every field is
// optional: the host may not report a model, a usable time span or usage, and a missing field is left out
// rather than guessed. Pure, so the rule is testable without a DOM.

import type { TranscriptItemVM } from "../../../data";
import { formatDuration } from "./rowSpec";

/** "850", "1.2k", "12k", "1.5M": a token count short enough for a footer. */
export function compactCount(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "";
  if (n < 1000) return String(Math.round(n));
  if (n < 10_000) return `${(Math.round(n / 100) / 10).toFixed(1).replace(/\.0$/, "")}k`;
  if (n < 1_000_000) return `${Math.round(n / 1000)}k`;
  return `${(Math.round(n / 100_000) / 10).toFixed(1).replace(/\.0$/, "")}M`;
}

/** The parts that are known, joined by a middle dot; empty when none is. */
export function turnMetaLabel(parts: { readonly model: string; readonly durationMillis: number; readonly tokens: number }): string {
  const fields = [
    parts.model.trim(),
    parts.durationMillis > 0 ? formatDuration(parts.durationMillis) : "",
    parts.tokens > 0 ? `${compactCount(parts.tokens)} tokens` : "",
  ];
  return fields.filter((f) => f !== "").join(" · ");
}

/**
 * The footer text per assistant message id: only the last assistant message of a turn carries it, and
 * only once the turn is over (an item still streaming, or the newest turn of a running session, has none).
 */
export function turnFooters(items: readonly TranscriptItemVM[], running: boolean): ReadonlyMap<string, string> {
  const byTurn = new Map<string, TranscriptItemVM[]>();
  for (const item of items) {
    const turn = byTurn.get(item.turnId);
    if (turn) turn.push(item);
    else byTurn.set(item.turnId, [item]);
  }
  const newestTurn = items[items.length - 1]?.turnId;
  const out = new Map<string, string>();
  for (const [turnId, turn] of byTurn) {
    if (running && turnId === newestTurn) continue;
    if (turn.some((i) => i.streaming !== undefined || i.provisional)) continue;
    const last = turn.findLast((i) => i.kind === "assistant_message");
    if (!last) continue;
    const start = Date.parse(turn[0]?.createdAt ?? "");
    const end = Date.parse(turn[turn.length - 1]?.updatedAt ?? "");
    const wall = Number.isFinite(start) && Number.isFinite(end) && end > start ? end - start : 0;
    const tokens = turn.filter((i) => i.kind === "usage").reduce((sum, i) => sum + i.metadata.inputTokens + i.metadata.outputTokens, 0);
    const model = last.metadata.model || turn.find((i) => i.metadata.model !== "")?.metadata.model || "";
    const label = turnMetaLabel({ model, durationMillis: wall, tokens });
    if (label !== "") out.set(last.id, label);
  }
  return out;
}
