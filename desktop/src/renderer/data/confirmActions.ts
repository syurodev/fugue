// The answers a pending confirm offers, shared by the Inbox card and the transcript card
// (FUG-178): a relayed vendor approval answers with its options, a native one with outcomes.

import type { PendingInteractionVM } from "./types";

export function resolveConfirmActions(item: PendingInteractionVM): {
  readonly usesOptionConfirm: boolean;
  readonly offerAllowOnce: boolean;
  readonly offerAllowSession: boolean;
} {
  const usesOptionConfirm = item.options.length > 0 && item.offeredOutcomes.includes("answered");
  const offerAllowOnce = !usesOptionConfirm && item.offeredOutcomes.includes("allowed_once");
  const offerAllowSession = !usesOptionConfirm && item.offeredOutcomes.includes("allowed_session");
  return { usesOptionConfirm, offerAllowOnce, offerAllowSession };
}

/** The option a relayed vendor approval offers for "allow" (host `approveOptionAllow`). */
export const RELAYED_ALLOW_OPTION_ID = "allow";

/**
 * The one-click answers of a confirm shown as a card (the transcript's): the
 * outcomes the Inbox's buttons send, without the option picker. A relayed
 * confirm allows by answering with its allow option; a native one allows with
 * the outcome it offers.
 */
export function resolveCardConfirmAnswers(item: PendingInteractionVM): {
  readonly allow: { readonly outcome: string; readonly optionId?: string } | null;
  readonly allowSession: boolean;
  readonly deny: boolean;
} {
  const { usesOptionConfirm, offerAllowOnce, offerAllowSession } = resolveConfirmActions(item);
  let allow: { readonly outcome: string; readonly optionId?: string } | null = null;
  if (usesOptionConfirm) {
    if (item.options.some((o) => o.id === RELAYED_ALLOW_OPTION_ID)) allow = { outcome: "answered", optionId: RELAYED_ALLOW_OPTION_ID };
  } else if (offerAllowOnce) {
    allow = { outcome: "allowed_once" };
  }
  return { allow, allowSession: offerAllowSession, deny: item.offeredOutcomes.includes("denied") };
}

/** A confirm whose risk or environment calls for care: danger risk, or any env tag but dev (FUG-199). */
export function isHighRiskConfirm(item: Pick<PendingInteractionVM, "risk" | "envTag">): boolean {
  const risk = item.risk.toLowerCase();
  if (risk === "destructive" || risk === "high") return true;
  const env = item.envTag.trim().toLowerCase();
  return env !== "" && env !== "dev";
}
