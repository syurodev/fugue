// The prod warning of a run (FUG-293), as data. The host decides when a statement needs the user's consent and says why; the dialog shows the
// reason and the whole statement, and "Run anyway" sends it again with the acknowledgment. The acknowledgment belongs to one send: nothing
// here keeps it, and nothing sets it except the user's confirmation of the dialog that names that statement.

import type { RunResultVM } from "../../../data";

export type WarningReason = "write" | "ddl" | "unknown" | "no_where" | "untrusted";

const KNOWN: ReadonlySet<string> = new Set<WarningReason>(["write", "ddl", "unknown", "no_where", "untrusted"]);

/** The host's reasons, in its own order; a word this app does not know is dropped, and no reason at all means the statement is not understood. */
export function reasonsOf(raw: readonly string[]): readonly WarningReason[] {
  const known = raw.filter((r): r is WarningReason => KNOWN.has(r));
  return known.length > 0 ? known : ["unknown"];
}

/** Why a statement the run stopped at needs the warning, from the kind and the remarks the host put on its result. */
export function reasonsOfResult(r: RunResultVM): readonly WarningReason[] {
  const kind: WarningReason = r.kind === "read" ? "unknown" : r.kind;
  return reasonsOf([kind, ...r.warnings]);
}

export const REASON_TEXT: Readonly<Record<WarningReason, string>> = {
  write: "It changes data.",
  ddl: "It changes the structure of the database.",
  unknown: "Fugue cannot tell whether it changes data, so it is treated as a write.",
  no_where: "It has no WHERE clause, so it applies to every row.",
  untrusted: "This session reads SQL in a way Fugue cannot check, so every statement is treated as a write.",
};

/** What the dialog is asking about: the text that will be sent again, and where it is in the file. */
export interface WarningAsk {
  readonly sql: string;
  /** The offset in the file of `sql`, so the results of the run again point at the right place. */
  readonly offset: number;
  readonly reasons: readonly WarningReason[];
  /** The connection's name and label, so the dialog says where the statement goes. */
  readonly connection: string;
  readonly label: string;
}

/** Whether a result is the host's mid-run refusal (an earlier statement made the session untrusted, so this one now needs the warning). */
export const isWarningResult = (r: RunResultVM): boolean => r.error?.code === "database.warning_required";
