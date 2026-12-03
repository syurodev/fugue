// The live state of the running turn, shown at the head of what the turn produced (desktop-app §5.4,
// vendor-runtime §5.1.1): "Queued…", then "Requesting…" or the vendor's own status, and the thinking tokens
// next to the reasoning or "Worked for…" line. Nothing of it is stored; when the turn ends nothing shows.

import type { TranscriptRow } from "./turnModel";

/** The text of an activity: "Queued…", "Requesting…", "Compacting…". Empty for no activity. */
export function activityLabel(activity: string): string {
  const name = activity.trim().replaceAll("_", " ");
  if (name === "") return "";
  return `${name.charAt(0).toUpperCase()}${name.slice(1)}…`;
}

/** "1,234 thinking tokens"; "1 thinking token". Empty when there are none. */
export function thinkingTokensLabel(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "";
  return `${Math.round(tokens).toLocaleString("en-US")} thinking ${Math.round(tokens) === 1 ? "token" : "tokens"}`;
}

export interface LivePlacement {
  /** A line of its own at the end of the transcript: the activity, with the tokens when no row carries them. */
  readonly statusLine: { readonly label: string; readonly tokens: string } | null;
  /** The key of the row (the last reasoning or work row) that shows the tokens beside its title. */
  readonly tokensRowKey: string | null;
}

const NONE: LivePlacement = { statusLine: null, tokensRowKey: null };

/** Where the live state shows. Nothing shows once the session is not running. */
export function placeLiveTurn(rows: readonly TranscriptRow[], running: boolean, activity: string, tokens: number): LivePlacement {
  const label = activityLabel(activity);
  const tokenText = thinkingTokensLabel(tokens);
  if (!running || (label === "" && tokenText === "")) return NONE;
  const last = rows[rows.length - 1];
  const carrier = tokenText !== "" && last !== undefined && (last.type === "work" || last.type === "reasoning") ? last.key : null;
  if (label === "" && carrier !== null) return { statusLine: null, tokensRowKey: carrier };
  return {
    statusLine: { label: label || "Thinking…", tokens: carrier === null ? tokenText : "" },
    tokensRowKey: carrier,
  };
}
