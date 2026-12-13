// The prefill adapter contract (agent-ui §10, FUG-303). A module that lets an agent fill its form registers one
// adapter for its screen: which host fields map to which parts of the form, how a value is written into the form
// state, and which fields change where a saved secret would be sent. The helpers below are pure, so a module's
// adapter is tested without React, and the form keeps one rule for every module:
//
//  * `applyDraft` writes the agent's values into the form and says which fields the agent filled.
//  * `stillAgentFilled` drops a field from that set once the user edits it (the marker goes with it).
//  * `agentChanges` lists what the agent changed against the saved item (the old -> new table, UIA-15).
//  * `clearsStoredSecret` is the UIA-14 rule: an endpoint the agent changed drops the stored secret on save.
//
// A secret field is never in an adapter: the host refuses one, and the form leaves it empty (UIA-05).
//
// To plug in a module (the Database form follows in D1d): define `PrefillAdapter<Form, Ctx>`, build the initial form
// with `applyDraft`, keep the returned set in state, filter it with `stillAgentFilled` on every edit, and read
// `agentChanges` and `clearsStoredSecret` at Save. The screen row goes in `AGENT_SCREENS` (data/agentUiModel.ts).

import { hasHiddenCharacters, visibleText } from "../data/sshText";

/** One field the agent may fill, mapped onto a module's form state `F`. `C` is whatever the module needs to resolve a value (other saved items, say). */
export interface PrefillField<F, C = undefined> {
  /** The field name the host registered for the screen. */
  readonly name: string;
  /** What the user reads in the marker and the old -> new table. */
  readonly label: string;
  /** Where a saved secret would be sent: host, port, user, key path, jump host (UIA-14). */
  readonly endpoint?: boolean;
  /** A change here moves a trust anchor (a CA or a client certificate), which the table flags (UIA-15). */
  readonly trustAnchor?: boolean;
  /** The value as the form shows it now: what the user reads. Compared as text unless `identity` is given. */
  read(form: F, ctx: C): string;
  /**
   * What decides whether two forms hold the same value, when the text shown can be the same for different values: a
   * reference shows a name, but two items can share one, so it compares by id. Defaults to `read`.
   */
  identity?(form: F, ctx: C): string;
  /** The form with the agent's value written in, or null when the value does not fit this form (nothing is changed). */
  write(form: F, value: string, ctx: C): F | null;
}

export interface PrefillAdapter<F, C = undefined> {
  /** The screen id the host registered, such as `ssh.config`. */
  readonly screen: string;
  /** In the order they are applied: a field that resets another (the authentication resets the key path) comes first. */
  readonly fields: readonly PrefillField<F, C>[];
}

const identityOf = <F, C>(field: PrefillField<F, C>, form: F, ctx: C): string => (field.identity ? field.identity(form, ctx) : field.read(form, ctx));

export interface Applied<F> {
  readonly form: F;
  /** The names of the fields the agent filled. The form shows a marker on each until the user edits it. */
  readonly filled: ReadonlySet<string>;
  /** The filled fields whose value carried a control, bidi or format character: it is shown as `<U+XXXX>` (UIA-08, UIA-T05). */
  readonly hidden: ReadonlySet<string>;
}

/**
 * Writes the draft's values into the form. Names the adapter does not know are ignored: the host already refused them.
 * A value passes through the invisible-character sanitiser first, so a control, bidi or format character reaches the form
 * as a visible `<U+XXXX>` and can neither reorder what the user reads nor hide in what they save.
 */
export function applyDraft<F, C>(adapter: PrefillAdapter<F, C>, form: F, draft: Readonly<Record<string, string>>, ctx: C): Applied<F> {
  let next = form;
  const filled = new Set<string>();
  const hidden = new Set<string>();
  for (const field of adapter.fields) {
    const raw = draft[field.name];
    if (raw === undefined) continue;
    const value = visibleText(raw, raw.length + 1);
    const written = field.write(next, value, ctx);
    if (written === null) continue;
    next = written;
    filled.add(field.name);
    if (hasHiddenCharacters(raw)) hidden.add(field.name);
  }
  return { form: next, filled, hidden };
}

/** The fields still holding the agent's value after an edit: a field the user changed leaves the set. */
export function stillAgentFilled<F, C>(adapter: PrefillAdapter<F, C>, filled: ReadonlySet<string>, before: F, after: F, ctx: C): ReadonlySet<string> {
  if (filled.size === 0) return filled;
  const kept = new Set<string>();
  for (const field of adapter.fields) {
    if (filled.has(field.name) && identityOf(field, before, ctx) === identityOf(field, after, ctx)) kept.add(field.name);
  }
  return kept.size === filled.size ? filled : kept;
}

export interface AgentChange {
  readonly name: string;
  readonly label: string;
  readonly before: string;
  readonly after: string;
  readonly endpoint: boolean;
  readonly trustAnchor: boolean;
}

/** What the agent still changes against the saved item, field by field: the old -> new table before Save. */
export function agentChanges<F, C>(adapter: PrefillAdapter<F, C>, filled: ReadonlySet<string>, saved: F, current: F, ctx: C): readonly AgentChange[] {
  const out: AgentChange[] = [];
  for (const field of adapter.fields) {
    if (!filled.has(field.name)) continue;
    if (identityOf(field, saved, ctx) === identityOf(field, current, ctx)) continue;
    const before = field.read(saved, ctx);
    const after = field.read(current, ctx);
    out.push({ name: field.name, label: field.label, before, after, endpoint: field.endpoint === true, trustAnchor: field.trustAnchor === true });
  }
  return out;
}

/**
 * UIA-14: saving a saved item whose endpoint the agent changed, and the user left as the agent set it, drops the stored
 * secret, unless the user typed a new one in the same Save. A field the user edited is not in `changes`, so it keeps the
 * form's own behaviour.
 */
export function clearsStoredSecret(changes: readonly AgentChange[], hasStoredSecret: boolean, typedSecret: boolean): boolean {
  return hasStoredSecret && !typedSecret && changes.some((change) => change.endpoint);
}
