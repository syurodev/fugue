import { useId, useState } from "react";
import { Badge } from "./Badge";
import { foldPaths, shortenPath } from "./pathDisplay";

/** Paths shown before the rest fold behind the "+N more" toggle. */
export const WRITE_SCOPE_FOLD = 6;

/** One path as a chip that never outgrows its row: the front of the path gives way, and a file name wider than the row wraps instead of being cut. */
export function PathChip({ path }: { readonly path: string }) {
  const { head, tail } = shortenPath(path);
  return (
    <Badge code title={path} className="max-w-full min-w-0 overflow-hidden whitespace-normal rounded-lg">
      <span className="sr-only">{path}</span>
      <span aria-hidden className="flex min-w-0">
        {head !== "" ? <span className="min-w-0 truncate">{head}</span> : null}
        <span className="max-w-full shrink-0 break-all">{tail}</span>
      </span>
    </Badge>
  );
}

/** The write scope of a task as a list of chips, folded past six paths. */
export function WriteScopeChips({ paths, stacked = false }: { readonly paths: readonly string[]; readonly stacked?: boolean }) {
  const [expanded, setExpanded] = useState(false);
  const listId = useId();
  const { shown, hidden } = foldPaths(paths, WRITE_SCOPE_FOLD, expanded);
  const foldable = paths.length > WRITE_SCOPE_FOLD;
  return (
    <div data-part="proposal-node-scope" className={stacked ? "flex min-w-0 shrink-0 flex-col gap-xxs" : "flex min-w-0 flex-wrap items-start gap-xs"}>
      <span className={stacked ? "text-caption uppercase text-fg-subtle" : "text-caption text-fg-muted"}>Write scope</span>
      <ul id={listId} aria-label="Write scope" className="m-0 flex min-w-0 flex-1 list-none flex-wrap items-center gap-xs p-0">
        {shown.map((s) => (
          <li key={s} className="m-0 flex min-w-0 max-w-full">
            <PathChip path={s} />
          </li>
        ))}
        {foldable ? (
          <li className="m-0 flex">
            <button
              type="button"
              data-part="proposal-node-scope-toggle"
              aria-expanded={expanded}
              aria-controls={listId}
              onClick={() => setExpanded((v) => !v)}
              className="kit-focus-ring cursor-pointer rounded-full bg-fill-soft px-md py-xxs text-small text-fg-muted transition-colors duration-[var(--duration-snappy)] hover:bg-hover-wash active:bg-pressed-wash"
            >
              {expanded ? "Show fewer" : `+${hidden} more`}
            </button>
          </li>
        ) : null}
      </ul>
    </div>
  );
}
