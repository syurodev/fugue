// How the Database form shows what an agent filled (FUG-307): a marker beside each field the agent filled and the user has not edited,
// and a small one on the tab that holds such a field, so a value on a tab the user is not looking at is not missed.

import { AgentMarker } from "../../agentui";
import type { DbTabId } from "./engines";

/** The adapter's names of the fields an agent filled and the user has not edited, and the ones whose value held hidden characters. */
export interface AgentFill {
  readonly filled: ReadonlySet<string>;
  readonly hidden: ReadonlySet<string> | undefined;
}

/** The marker of one field, or nothing when the agent did not fill it (or the form was not opened by an agent). */
export function agentMark(fill: AgentFill | undefined, field: string, compact = false) {
  return fill?.filled.has(field) ? <AgentMarker field={field} hidden={fill.hidden?.has(field) === true} compact={compact} /> : undefined;
}

const TAB_FIELDS: Readonly<Record<DbTabId, readonly string[]>> = {
  general: ["name", "engine", "host", "port", "database", "user", "auth", "comment", "save_mode", "scope"],
  ssh: ["ssh_config", "ssl_mode", "ca_path", "cert_path", "key_path"],
  schemas: ["schema_filter"],
  advanced: [],
};

/** On a tab that holds a field the agent filled. */
export function AgentTabMarker({ tab, fill }: { readonly tab: DbTabId; readonly fill: AgentFill | undefined }) {
  const any = TAB_FIELDS[tab].some((f) => fill?.filled.has(f));
  return any ? <AgentMarker field={`tab-${tab}`} compact /> : null;
}
