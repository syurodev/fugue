// The three status-category icons of the task hub (Jira's todo / in progress /
// done groups), colored by semantic status tokens.

import { CircleCheck, CircleDashed, CircleDot } from "lucide-react";
import { cn } from "../../../kit";
import type { WorkItemStatusCategoryVM } from "../../data";

const ICONS: Readonly<Record<WorkItemStatusCategoryVM, typeof CircleDashed>> = {
  todo: CircleDashed,
  in_progress: CircleDot,
  done: CircleCheck,
};

const TONES: Readonly<Record<WorkItemStatusCategoryVM, string>> = {
  todo: "text-fg-muted",
  in_progress: "text-status-info",
  done: "text-status-success",
};

export function StatusIcon({ category, className }: { readonly category: WorkItemStatusCategoryVM; readonly className?: string }) {
  const Icon = ICONS[category];
  return <Icon className={cn("size-[var(--icon-sm)] shrink-0", TONES[category], className)} strokeWidth={1.5} aria-hidden />;
}

export const STATUS_TONE: Readonly<Record<WorkItemStatusCategoryVM, string>> = TONES;
