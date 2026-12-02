import type { SyntaxToken } from "../../../../kit";

export interface HighlightRequest {
  readonly id: number;
  readonly code: string;
  readonly lang: string;
}

export type HighlightResponse =
  | { readonly id: number; readonly ok: true; readonly lines: readonly (readonly SyntaxToken[])[] }
  | { readonly id: number; readonly ok: false };

/** Code longer than this stays plain text: highlighting it would cost more than it shows. */
export const HIGHLIGHT_MAX_CHARS = 120_000;
