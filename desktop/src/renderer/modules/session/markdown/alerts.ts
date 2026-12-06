/** GitHub alerts: `> [!NOTE]` and its four siblings, turned from a blockquote into an alert (FUG-202). */
export const ALERT_KINDS = ["note", "tip", "important", "warning", "caution"] as const;
export type AlertKind = (typeof ALERT_KINDS)[number];

/** The class a marked blockquote carries; the sanitize schema lets exactly these through. */
export const ALERT_CLASS_PREFIX = "gfm-alert-";

interface AlertNode {
  type: string;
  value?: string;
  children?: AlertNode[];
  data?: { hProperties?: Record<string, unknown> };
}

const MARKER = /^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\][ \t]*(?:\r?\n|$)/i;

/** The alert kind of a `gfm-alert-*` class name, or null. */
export function alertKindOf(className: string | undefined): AlertKind | null {
  const found = ALERT_KINDS.find((kind) => className?.split(/\s+/).includes(ALERT_CLASS_PREFIX + kind));
  return found ?? null;
}

function markBlockquote(node: AlertNode): void {
  const paragraph = node.children?.[0];
  const text = paragraph?.type === "paragraph" ? paragraph.children?.[0] : undefined;
  if (!paragraph || text?.type !== "text" || typeof text.value !== "string") return;
  const match = MARKER.exec(text.value);
  if (!match?.[1]) return;
  text.value = text.value.slice(match[0].length);
  if (text.value === "") paragraph.children = paragraph.children?.slice(1);
  if (paragraph.children?.length === 0) node.children = node.children?.slice(1);
  node.data = { ...node.data, hProperties: { ...node.data?.hProperties, className: [ALERT_CLASS_PREFIX + match[1].toLowerCase()] } };
}

function walk(node: AlertNode): void {
  if (node.type === "blockquote") markBlockquote(node);
  for (const child of node.children ?? []) walk(child);
}

/** Remark step: strips the `[!KIND]` marker line and tags the blockquote with its kind. */
export const remarkAlerts = () => (tree: AlertNode) => walk(tree);
