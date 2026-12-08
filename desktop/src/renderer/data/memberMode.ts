/**
 * The mode each member of a team will run in (orchestration §5.3, FUG-233).
 * The host decides the same way when it starts the member; the card shows it
 * before approval. A read role always plans. A write role takes the lead
 * session's mode as it is when the member starts, except that a planning lead
 * does not make its writers plan, and a mode the lead's vendor spells
 * differently, or the member's vendor lacks, falls back to the per-role default.
 */

export type MemberApproval = "plan" | "ask" | "auto" | "full";

export interface MemberModeInput {
  /** The role's permission: "read" or "write"; anything else is unknown. */
  readonly permission: string;
  /** The lead session's Fugue approval mode; "" when unknown. */
  readonly leadApproval: string;
  /** The lead session's native permission mode, in its vendor's own name; "" when unknown. */
  readonly leadPermission: string;
  /** The native modes the member's vendor allows; empty when its capability is not known yet. */
  readonly vendorModes: readonly string[];
}

export interface MemberModeVM {
  readonly approval: MemberApproval;
  /** The native mode the member's vendor will start in; "" keeps the vendor's default. */
  readonly native: string;
  /** "inherited" from the lead, "read-only" for a read role, "default" when the role's own default applies. */
  readonly source: "inherited" | "read-only" | "default";
}

const APPROVAL_LABELS: Readonly<Record<MemberApproval, string>> = {
  plan: "Plan (read-only)",
  ask: "Ask",
  auto: "Auto",
  full: "Full access",
};

const INHERITABLE: readonly string[] = ["ask", "auto", "full"];

/** The mode a member of the proposed team will run in. */
export function memberMode(input: MemberModeInput): MemberModeVM {
  if (input.permission !== "write") return { approval: "plan", native: "", source: "read-only" };
  const inherited = INHERITABLE.includes(input.leadApproval);
  const native = input.leadPermission !== "plan" && input.vendorModes.includes(input.leadPermission) ? input.leadPermission : "";
  return { approval: inherited ? (input.leadApproval as MemberApproval) : "ask", native, source: inherited ? "inherited" : "default" };
}

const SOURCE_NOTES: Readonly<Record<MemberModeVM["source"], string>> = {
  inherited: "from the lead",
  "read-only": "a read role never writes",
  default: "the role's default",
};

/** The line the card shows for a member's mode: "Mode: Auto (from the lead)". */
export function memberModeLine(mode: MemberModeVM): string {
  return `Mode: ${APPROVAL_LABELS[mode.approval]} (${SOURCE_NOTES[mode.source]})`;
}
