// The status-category glyph of a task in the session header's dropdown (the
// Tasks module has its own copy; modules never import each other).

import { CircleCheck, CircleDashed, CircleDot } from "lucide-react";
import { cn } from "../../../../kit";
import type { WorkItemStatusCategoryVM } from "../../../data";

const ICONS: Readonly<Record<WorkItemStatusCategoryVM, typeof CircleDashed>> = { todo: CircleDashed, in_progress: CircleDot, done: CircleCheck };
const TONES: Readonly<Record<WorkItemStatusCategoryVM, string>> = { todo: "text-fg-muted", in_progress: "text-status-info", done: "text-status-success" };

export function StatusGlyph({ category }: { readonly category: WorkItemStatusCategoryVM }) {
  const Icon = ICONS[category];
  return <Icon className={cn("size-[var(--icon-sm)] shrink-0", TONES[category])} strokeWidth={1.5} aria-hidden />;
}
