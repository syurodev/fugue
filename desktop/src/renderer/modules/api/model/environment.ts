// The environment editor's draft and its checks (FUG-351, api-client.mdx §4.3, §6 and AC-21). The label has no default: the user
// chooses one, and Save names what is missing (the label first) instead of writing. A secret variable holds the name of a secret and never a value; the draft has no
// place to keep one, and switching a variable to secret drops the value it had.

import type { ApiEnvironmentVM, ApiEnvVariableVM, SaveEnvironmentInput } from "../../../data";

export const ENV_PRESETS = ["dev", "uat", "stg", "prod"] as const;
/** internal/apiclient MaxLabelRunes. The kit exports no label limit and a module cannot import the database module's copy. */
const ENV_LABEL_MAX = 32;
export const MAX_ORIGINS = 64;
const FILE_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const LABEL_CHARS = /^[a-z0-9._-]+$/;
const VARIABLE_NAME = /^[A-Za-z_][A-Za-z0-9_.-]{0,63}$/;

export type SecretScope = "global" | "workspace";

export interface VariableDraft {
  /** A key for the list, not sent. */
  readonly key: string;
  readonly name: string;
  readonly secret: boolean;
  /** Always "" while `secret` is true. */
  readonly value: string;
  readonly secretRef: string;
  readonly secretScope: SecretScope;
}

export interface OriginDraft {
  readonly key: string;
  readonly text: string;
}

export interface EnvDraft {
  /** The file name; fixed once the environment is saved. */
  readonly name: string;
  readonly label: string;
  readonly color: string;
  readonly variables: readonly VariableDraft[];
  readonly origins: readonly OriginDraft[];
  readonly warnBeforeProdWrites: boolean;
}

let counter = 0;
export const nextKey = (): string => `k${++counter}`;

export const emptyVariable = (): VariableDraft => ({ key: nextKey(), name: "", secret: false, value: "", secretRef: "", secretScope: "global" });
export const emptyOrigin = (): OriginDraft => ({ key: nextKey(), text: "" });

/** A new environment: no label (the user must choose one), the prod warning on. */
export const emptyEnvDraft = (): EnvDraft => ({ name: "", label: "", color: "", variables: [], origins: [], warnBeforeProdWrites: true });

export function draftFromEnvironment(env: ApiEnvironmentVM): EnvDraft {
  return {
    name: env.name,
    label: env.label,
    color: env.color,
    variables: env.variables.map(
      (v: ApiEnvVariableVM): VariableDraft => ({
        key: nextKey(),
        name: v.name,
        secret: v.secret,
        value: v.secret ? "" : v.value,
        secretRef: v.secret ? v.secretRef : "",
        secretScope: v.secretScope,
      }),
    ),
    origins: env.origins.map((text) => ({ key: nextKey(), text })),
    warnBeforeProdWrites: env.warnBeforeProdWrites,
  };
}

/** Turns a variable secret or plain; going secret drops the typed value, going plain drops the secret's name. */
export function withSecret(variable: VariableDraft, secret: boolean): VariableDraft {
  return secret ? { ...variable, secret: true, value: "" } : { ...variable, secret: false, secretRef: "", secretScope: "global" };
}

export function normalizeLabel(label: string): string {
  return label.trim().toLowerCase();
}

export function isProdLabel(label: string): boolean {
  return normalizeLabel(label) === "prod";
}

export interface DraftErrors {
  readonly name?: string;
  readonly label?: string;
  readonly variables: Readonly<Record<string, { readonly name?: string; readonly secretRef?: string }>>;
  readonly origins: Readonly<Record<string, string>>;
}

export function labelError(label: string): string | undefined {
  const normal = normalizeLabel(label);
  if (normal === "") return "Choose an environment label.";
  if (Array.from(normal).length > ENV_LABEL_MAX) return `Use at most ${ENV_LABEL_MAX} characters.`;
  if (!LABEL_CHARS.test(normal)) return "Use letters, digits and . _ - only.";
  return undefined;
}

export function originError(text: string): string | undefined {
  if (text === "" || text.trim() !== text) return "Enter an origin without spaces around it.";
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return "Enter an origin such as https://api.example.internal.";
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") return "The scheme must be http or https.";
  if (url.username !== "" || url.password !== "") return "An origin has no user name or password.";
  if (url.pathname !== "/" || url.search !== "" || url.hash !== "" || text.endsWith("/")) return "An origin is a scheme, a host and a port, with no path.";
  return undefined;
}

/** Every problem of a draft, keyed so the form can show each next to its field. `taken` holds the file names of the other environments. */
export function validateDraft(draft: EnvDraft, isNew: boolean, taken: ReadonlySet<string>): DraftErrors {
  const variables: Record<string, { name?: string; secretRef?: string }> = {};
  const seen = new Set<string>();
  for (const v of draft.variables) {
    const problem: { name?: string; secretRef?: string } = {};
    if (!VARIABLE_NAME.test(v.name)) problem.name = v.name === "" ? "Enter a variable name." : "Start with a letter or _, then letters, digits and . _ -.";
    else if (seen.has(v.name)) problem.name = "Another variable has this name.";
    seen.add(v.name);
    if (v.secret && v.secretRef.trim() === "") problem.secretRef = "Pick the secret this variable uses.";
    if (problem.name || problem.secretRef) variables[v.key] = problem;
  }
  const origins: Record<string, string> = {};
  for (const o of draft.origins) {
    const problem = originError(o.text);
    if (problem) origins[o.key] = problem;
  }
  const errors: { name?: string; label?: string } = {};
  if (isNew) {
    if (!FILE_NAME.test(draft.name)) errors.name = draft.name === "" ? "Enter a name." : "Use letters, digits and . _ -, starting with a letter or digit.";
    else if (taken.has(draft.name.toLowerCase())) errors.name = "An environment with this name already exists.";
  }
  const label = labelError(draft.label);
  if (label) errors.label = label;
  return { ...errors, variables, origins };
}

export function hasErrors(errors: DraftErrors): boolean {
  return errors.name !== undefined || errors.label !== undefined || Object.keys(errors.variables).length > 0 || Object.keys(errors.origins).length > 0;
}

export function toSaveInput(draft: EnvDraft, version: string): SaveEnvironmentInput {
  return {
    name: draft.name,
    version,
    label: normalizeLabel(draft.label),
    color: draft.color,
    variables: draft.variables.map((v) => ({
      name: v.name,
      secret: v.secret,
      value: v.secret ? "" : v.value,
      secretRef: v.secret ? v.secretRef : "",
      secretScope: v.secretScope,
    })),
    origins: draft.origins.map((o) => o.text),
    warnBeforeProdWrites: draft.warnBeforeProdWrites,
  };
}

/** Whether the draft differs from what is saved, by what a save would send. */
export function isDirty(draft: EnvDraft, saved: ApiEnvironmentVM | undefined): boolean {
  const base = saved ? draftFromEnvironment(saved) : emptyEnvDraft();
  return JSON.stringify(toSaveInput(draft, "")) !== JSON.stringify(toSaveInput(base, ""));
}

export interface ColorChoice {
  /** What the host stores: `#rrggbb`. */
  readonly hex: string;
  readonly name: string;
  /** The class that paints the swatch. Each is written out whole so the stylesheet generator finds it. */
  readonly swatch: string;
}

const hexOf = (r: number, g: number, b: number): string => `#${[r, g, b].map((n) => n.toString(16).padStart(2, "0")).join("")}`;

export const ENV_COLORS: readonly ColorChoice[] = [
  { hex: hexOf(239, 68, 68), name: "Red", swatch: "bg-palette-red" },
  { hex: hexOf(249, 115, 22), name: "Orange", swatch: "bg-palette-orange" },
  { hex: hexOf(234, 179, 8), name: "Yellow", swatch: "bg-palette-yellow" },
  { hex: hexOf(34, 197, 94), name: "Green", swatch: "bg-palette-green" },
  { hex: hexOf(20, 184, 166), name: "Teal", swatch: "bg-palette-teal" },
  { hex: hexOf(59, 130, 246), name: "Blue", swatch: "bg-palette-blue" },
  { hex: hexOf(139, 92, 246), name: "Violet", swatch: "bg-palette-violet" },
  { hex: hexOf(236, 72, 153), name: "Pink", swatch: "bg-palette-pink" },
];

/** The swatch class a stored color names, or undefined for none or a color that is not one of the choices. */
export function swatchOf(color: string): string | undefined {
  return ENV_COLORS.find((c) => c.hex === color.toLowerCase())?.swatch;
}
