// The old -> new table of a saved item the agent changed (agent-ui UIA-15), and the warning that the stored secret
// goes when an endpoint changed (UIA-14). Every value is shown through the invisible-character sanitiser.

import { ArrowRight } from "lucide-react";
import { Badge, Banner } from "../../kit";
import { visibleText } from "../data";
import type { AgentChange } from "./adapter";

const VALUE_MAX = 120;

export interface AgentDiffProps {
  readonly changes: readonly AgentChange[];
  /** UIA-14 will drop the stored secret on this Save. */
  readonly clearsSecret: boolean;
  /** What the secret is called here: "password". */
  readonly secretName: string;
}

export function AgentDiff({ changes, clearsSecret, secretName }: AgentDiffProps) {
  if (changes.length === 0) return null;
  return (
    <section
      data-part="agent-diff"
      aria-label="What the agent changed"
      className="flex flex-col gap-sm rounded-lg border border-border-subtle bg-surface-base p-lg"
    >
      <h3 className="m-0 text-label text-fg">What the agent changed</h3>
      <ul className="m-0 flex list-none flex-col gap-xs p-0">
        {changes.map((change) => (
          <li
            key={change.name}
            data-part="agent-diff-row"
            data-field={change.name}
            data-endpoint={change.endpoint || undefined}
            className="flex flex-wrap items-center gap-x-md gap-y-xxs text-small"
          >
            <span className="min-w-[88px] text-fg-muted">{change.label}</span>
            <span data-part="agent-diff-old" className="font-mono text-code-small text-fg-muted line-through">
              {visibleText(change.before, VALUE_MAX) || "(empty)"}
            </span>
            <ArrowRight className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-label="becomes" role="img" />
            <span
              data-part="agent-diff-new"
              className={
                change.endpoint ? "rounded-xs bg-tone-warning-bg px-xs font-mono text-code-small text-tone-warning-fg" : "font-mono text-code-small text-fg"
              }
            >
              {visibleText(change.after, VALUE_MAX) || "(empty)"}
            </span>
            {change.endpoint ? (
              <Badge variant="status" status="warning">
                Where it connects
              </Badge>
            ) : null}
            {change.trustAnchor ? (
              <Badge variant="status" status="danger">
                Trust anchor changed
              </Badge>
            ) : null}
          </li>
        ))}
      </ul>
      {clearsSecret ? (
        <Banner kind="warning" message={`The stored ${secretName} is removed when you save, because the agent changed where this connects.`} />
      ) : null}
    </section>
  );
}
