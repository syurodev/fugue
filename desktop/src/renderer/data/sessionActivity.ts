// Patching one session's live activity into the cached session list (host-api v0.28). The activity is never
// stored by the host, so a live event updates the cache in place and the list is not read again.

import type { VendorSessionVM } from "./composerTypes";

/** The list with this session's activity set; the same list object when the session is not in it or nothing changed. */
export function patchSessionActivity(
  list: readonly VendorSessionVM[] | undefined,
  sessionId: string,
  activity: string,
  thinkingTokens: number,
  subagentParentItemId = "",
  subagentEvents = 0,
  backgroundAgents = 0,
): readonly VendorSessionVM[] | undefined {
  const index = list?.findIndex((s) => s.sessionId === sessionId) ?? -1;
  const held = list?.[index];
  if (
    !list ||
    !held ||
    (held.activity === activity &&
      held.activityThinkingTokens === thinkingTokens &&
      held.subagentParentItemId === subagentParentItemId &&
      held.subagentEvents === subagentEvents &&
      held.backgroundAgents === backgroundAgents)
  ) {
    return list;
  }
  return list.map((s, i) =>
    i === index ? { ...s, activity, activityThinkingTokens: thinkingTokens, subagentParentItemId, subagentEvents, backgroundAgents } : s,
  );
}
