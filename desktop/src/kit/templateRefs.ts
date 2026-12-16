// The `{{name}}` references of a text (api-client.mdx §4.2). One pattern for the editors that draw them and the screens that count them, so
// the two never disagree about what a reference is. No CodeMirror import: callers can hold this without pulling the editor into their bundle.

export interface TemplateRef {
  readonly name: string;
  /** Offsets of the whole `{{name}}`, braces included. */
  readonly from: number;
  readonly to: number;
}

const PATTERN = /\{\{\s*([A-Za-z_][\w.-]*)\s*\}\}/g;

/** Every reference in `text`, in order. A name starts with a letter or `_` and may hold letters, digits, `_`, `.` and `-`. */
export function templateRefs(text: string): TemplateRef[] {
  const out: TemplateRef[] = [];
  for (const match of text.matchAll(PATTERN)) {
    const name = match[1];
    if (name !== undefined) out.push({ name, from: match.index, to: match.index + match[0].length });
  }
  return out;
}

/** How a reference is drawn: `plain` has a value, `secret` is a secret variable (a lock, never a value), `missing` is not defined. */
export type TemplateTone = "plain" | "secret" | "missing";

export interface TemplateDescription {
  readonly tone: TemplateTone;
  /** What the hover shows. For a secret variable the owner passes the name and nothing else. */
  readonly hover: string;
}

/** Makes an editor draw `{{name}}` references and describe them on hover (FUG-352). The owner knows the environment; the editor knows nothing of it. */
export interface TemplateVariables {
  readonly describe: (name: string) => TemplateDescription;
}
