import { cn } from "./cn";
import { ScrollArea } from "./ScrollArea";

export interface ApprovalDetailRow {
  readonly key: string;
  readonly label: string;
  /** Text shown for the field; an object or list is pretty-printed JSON. */
  readonly value: string;
  /** Shown in the monospace face: commands, paths and structured values, not prose. */
  readonly mono: boolean;
}

const KNOWN_LABELS: Readonly<Record<string, string>> = {
  command: "Command",
  cwd: "Working dir",
  env: "Env",
  file_path: "File",
  description: "Description",
  timeout: "Timeout",
};

function labelFor(key: string): string {
  const known = KNOWN_LABELS[key];
  if (known) return known;
  const spaced = key.replace(/[_-]+/g, " ").trim();
  return spaced === "" ? key : spaced.charAt(0).toUpperCase() + spaced.slice(1);
}

function formatEnv(env: Record<string, unknown>): string {
  return Object.entries(env)
    .map(([name, value]) => `${name}=${typeof value === "string" ? value : JSON.stringify(value)}`)
    .join("\n");
}

function rowFor(key: string, value: unknown): ApprovalDetailRow {
  const label = labelFor(key);
  if (typeof value === "string") {
    return { key, label, value, mono: key !== "description" };
  }
  if (key === "env" && typeof value === "object" && value !== null && !Array.isArray(value)) {
    return { key, label, value: formatEnv(value as Record<string, unknown>), mono: true };
  }
  if (typeof value === "object" && value !== null) {
    return { key, label, value: JSON.stringify(value, null, 2), mono: true };
  }
  return { key, label, value: String(value), mono: false };
}

/**
 * Reads a tool input as labelled rows, command first. Undefined when the text is not a
 * non-empty JSON object, so the caller shows the verbatim text instead.
 */
export function parseApprovalDetail(raw: string): readonly ApprovalDetailRow[] | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return undefined;
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return undefined;
  const entries = Object.entries(parsed as Record<string, unknown>);
  if (entries.length === 0) return undefined;
  const rows = entries.map(([key, value]) => rowFor(key, value));
  // The command is what the person is deciding on; it leads, and the rest keep the vendor's order.
  return [...rows.filter((r) => r.key === "command"), ...rows.filter((r) => r.key !== "command")];
}

/** The verbatim text of an approval's detail, as labelled rows when it is a JSON object. */
export function ApprovalDetailView({ detail, className }: { detail: string; className?: string }) {
  const rows = parseApprovalDetail(detail);
  return (
    <ScrollArea orientation="both" className={cn("max-h-48 rounded-md border border-border-subtle bg-surface-tinted p-md", className)}>
      {rows ? (
        <dl data-part="approval-detail-rows" className="m-0 grid grid-cols-[auto_minmax(0,1fr)] gap-x-lg gap-y-sm">
          {rows.map((row) => (
            <div key={row.key} data-part="approval-detail-row" className="col-span-2 grid grid-cols-subgrid items-baseline">
              <dt className="text-caption text-fg-muted">{row.label}</dt>
              <dd className={cn("m-0 whitespace-pre-wrap break-words text-fg", row.mono ? "font-mono text-code-small" : "text-small")}>{row.value}</dd>
            </div>
          ))}
        </dl>
      ) : (
        <pre className="m-0 whitespace-pre-wrap break-words font-mono text-code-small text-fg">{detail}</pre>
      )}
    </ScrollArea>
  );
}
