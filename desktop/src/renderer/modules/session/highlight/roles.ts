import type { SyntaxRole } from "../../../../kit";

// Shiki's css-variables theme names its colours `var(--shiki-token-keyword)`
// and so on. The worker maps each to a role of the app's own syntax tokens, so
// no colour value or style string ever reaches the page.
const ROLE_BY_VARIABLE: Readonly<Record<string, SyntaxRole>> = {
  "--shiki-foreground": "plain",
  "--shiki-token-constant": "number",
  "--shiki-token-string": "string",
  "--shiki-token-string-expression": "string",
  "--shiki-token-comment": "comment",
  "--shiki-token-keyword": "keyword",
  "--shiki-token-parameter": "variable",
  "--shiki-token-function": "function",
  "--shiki-token-punctuation": "operator",
  "--shiki-token-link": "meta",
};

const VARIABLE = /^var\((--[a-z-]+)\)$/;

export function roleOfColor(color: string | undefined): SyntaxRole {
  const name = color ? VARIABLE.exec(color)?.[1] : undefined;
  return (name ? ROLE_BY_VARIABLE[name] : undefined) ?? "plain";
}
