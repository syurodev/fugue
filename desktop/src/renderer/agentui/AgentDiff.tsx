// The old -> new table of a saved item the agent changed (agent-ui UIA-15), and the warning that the stored secret
// goes when an endpoint changed (UIA-14). Every value is shown through the invisible-character sanitiser. A value wraps
// in full and is never clipped: the end of a host name or a path is the part that matters.

import { Badge, Banner, Table, TableBody, TableCaption, TableCell, TableHead, TableHeader, TableRow } from "../../kit";
import { visibleText } from "../data";
import type { AgentChange } from "./adapter";

/** Far past any field the host accepts (a path is at most 4096 bytes), so a long value is shown whole. */
const VALUE_MAX = 4096;

export interface AgentDiffProps {
  readonly changes: readonly AgentChange[];
  /** UIA-14 will drop the stored secret on this Save. */
  readonly clearsSecret: boolean;
  /** What the secret is called here: "password". */
  readonly secretName: string;
}

const VALUE_CELL = "min-w-0 whitespace-normal break-all font-mono text-code-small";

export function AgentDiff({ changes, clearsSecret, secretName }: AgentDiffProps) {
  if (changes.length === 0) return null;
  const hasEndpoint = changes.some((c) => c.endpoint);
  return (
    <section
      data-part="agent-diff"
      aria-label="What the agent changed"
      className="flex flex-col gap-sm rounded-lg border border-border-subtle bg-surface-base p-lg"
    >
      <Table className="table-fixed caption-top">
        <TableCaption className="mb-sm text-label text-fg">
          What the agent changed
          {hasEndpoint ? <span className="block text-small font-normal text-fg-muted">Endpoint rows change where the connection goes.</span> : null}
        </TableCaption>
        <TableHeader>
          <TableRow>
            <TableHead scope="col" className="w-[76px]">
              Field
            </TableHead>
            <TableHead scope="col">Was</TableHead>
            <TableHead scope="col">Now</TableHead>
            <TableHead scope="col" className="w-[150px]">
              Flag
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {changes.map((change) => (
            <TableRow key={change.name} data-part="agent-diff-row" data-field={change.name} data-endpoint={change.endpoint || undefined}>
              <TableHead scope="row" className="h-auto break-words whitespace-normal py-2 align-top text-fg">
                {change.label}
              </TableHead>
              <TableCell data-part="agent-diff-old" className={`${VALUE_CELL} text-fg-muted line-through`}>
                {visibleText(change.before, VALUE_MAX) || "(empty)"}
              </TableCell>
              <TableCell data-part="agent-diff-new" className={`${VALUE_CELL} ${change.endpoint ? "bg-tone-warning-bg text-tone-warning-fg" : "text-fg"}`}>
                {visibleText(change.after, VALUE_MAX) || "(empty)"}
              </TableCell>
              <TableCell className="whitespace-normal">
                <span className="flex flex-wrap gap-xs">
                  {change.endpoint ? (
                    <Badge variant="status" status="warning">
                      Endpoint
                    </Badge>
                  ) : null}
                  {change.trustAnchor ? (
                    <Badge variant="status" status="danger">
                      Trust anchor changed
                    </Badge>
                  ) : null}
                </span>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
      {clearsSecret ? (
        <Banner kind="warning" message={`The stored ${secretName} is removed when you save, because the agent changed where this connects.`} />
      ) : null}
    </section>
  );
}
