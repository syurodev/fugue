import { FileText, Folder } from "lucide-react";
import { cn } from "../../../../kit";

/** One look for a file or folder everywhere: in prose, in tool rows and in search results. */
export function FileBadge({
  path,
  lines,
  folder = false,
  struck = false,
}: {
  readonly path: string;
  /** A line range such as `270-285`. */
  readonly lines?: string;
  readonly folder?: boolean;
  /** A deleted file: struck through and faint. */
  readonly struck?: boolean;
}) {
  const Icon = folder ? Folder : FileText;
  return (
    <span
      data-part="file-badge"
      title={lines ? `${path}:${lines}` : path}
      className={cn(
        "inline-flex min-h-[var(--control-xs)] max-w-full items-center gap-xs rounded-full border border-border-subtle bg-surface-base px-md align-middle",
        struck && "opacity-60",
      )}
    >
      <Icon className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
      <span className={cn("truncate font-mono text-code-small text-fg", struck && "line-through")}>{path}</span>
      {lines ? <span className="shrink-0 font-mono text-code-small text-fg-subtle">:{lines}</span> : null}
    </span>
  );
}

const FILE_REF = /^((?:[\w.-]+\/)+[\w.-]+\.[A-Za-z0-9]+|[\w-]+\.[A-Za-z]{1,6})(?::(\d+(?:-\d+)?))?$/;

/** A code span that names a file, as `path` and an optional line range; undefined for any other code. */
export function parseFileRef(code: string): { path: string; lines?: string } | undefined {
  const m = FILE_REF.exec(code.trim());
  if (!m?.[1]) return undefined;
  return m[2] ? { path: m[1], lines: m[2] } : { path: m[1] };
}
