// Pure edits of a request draft (FUG-352): rows of the key and value tables, bulk edit text, and the question of whether anything changed.

import type { ApiKvVM, ApiMultipartVM, ApiRequestDraftVM } from "../../../../data";

export const EMPTY_KV: ApiKvVM = { key: "", value: "", enabled: true };
export const EMPTY_PART: ApiMultipartVM = { name: "", value: "", filePath: "", contentType: "", enabled: true };

/** True when the two drafts would write different files. `rest` is what the editor never changes, so it is not compared. */
export function sameDraft(a: ApiRequestDraftVM, b: ApiRequestDraftVM): boolean {
  return JSON.stringify({ ...a, rest: 0 }) === JSON.stringify({ ...b, rest: 0 });
}

export function setAt<T>(list: readonly T[], index: number, next: T): T[] {
  return list.map((item, i) => (i === index ? next : item));
}

export function removeAt<T>(list: readonly T[], index: number): T[] {
  return list.filter((_, i) => i !== index);
}

/** A row with no key and no value is the empty row the table always ends with; it is not part of the request. */
export function isBlankRow(kv: ApiKvVM): boolean {
  return kv.key === "" && kv.value === "";
}

/** The rows without the trailing blank one, which is the table's way to add a row and never belongs in the file. */
export function withoutBlank(list: readonly ApiKvVM[]): ApiKvVM[] {
  return list.filter((kv) => !isBlankRow(kv));
}

/** Bulk edit: one `key: value` per line, a disabled row starts with `# `. */
export function kvToText(list: readonly ApiKvVM[]): string {
  return withoutBlank(list)
    .map((kv) => `${kv.enabled ? "" : "# "}${kv.key}: ${kv.value}`)
    .join("\n");
}

export function textToKv(text: string): ApiKvVM[] {
  const rows: ApiKvVM[] = [];
  for (const raw of text.split(/\r?\n/)) {
    const disabled = raw.startsWith("# ");
    const line = disabled ? raw.slice(2) : raw;
    if (line.trim() === "") continue;
    const colon = line.indexOf(":");
    const key = (colon < 0 ? line : line.slice(0, colon)).trim();
    const value = colon < 0 ? "" : line.slice(colon + 1).trim();
    rows.push({ key, value, enabled: !disabled });
  }
  return rows;
}

/** The method of the HTTP verbs the editor offers; a request file may hold another, which stays selectable. */
export const METHODS: readonly string[] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
