// Text an SSH server or a config file supplied: a fingerprint, a code, a name (FUG-287). It is rendered as plain
// text with every control and bidi character made visible, so it cannot reorder what the user reads, and a value that
// carried one says so.

import { cn } from "../../../kit";
import { hasHiddenCharacters, visibleText } from "../../data";

export function ServerText({ text, mono = false, className }: { readonly text: string; readonly mono?: boolean; readonly className?: string }) {
  const flagged = hasHiddenCharacters(text);
  return (
    <span
      data-part="server-text"
      data-flagged={flagged ? "true" : undefined}
      title={flagged ? "This value contains hidden characters, shown as <U+XXXX>." : undefined}
      className={cn("min-w-0 break-all", mono && "font-mono text-code-small", flagged && "text-status-warning", className)}
    >
      {visibleText(text)}
    </span>
  );
}
