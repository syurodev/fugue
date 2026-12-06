import { AlertTriangle, CircleCheck, CircleDashed, CircleDot, Link2, X } from "lucide-react";
import { Badge, cn, IconButton } from "../../../kit";
import type { WorkItemChipVM, WorkItemStatusCategoryVM } from "../../data";

const STATUS_ICONS: Readonly<Record<WorkItemStatusCategoryVM, typeof CircleDashed>> = {
  todo: CircleDashed,
  in_progress: CircleDot,
  done: CircleCheck,
};

const STATUS_TONES: Readonly<Record<WorkItemStatusCategoryVM, string>> = {
  todo: "text-fg-muted",
  in_progress: "text-status-info",
  done: "text-status-success",
};

export function WorkItemStatusGlyph({ category }: { readonly category: WorkItemStatusCategoryVM | "" }) {
  if (category === "") {
    return <Link2 className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />;
  }
  const Icon = STATUS_ICONS[category];
  return <Icon className={cn("size-[var(--icon-xs)] shrink-0", STATUS_TONES[category])} strokeWidth={1.5} aria-hidden />;
}

export interface ProposalWorkItemChipProps {
  readonly chip: WorkItemChipVM;
  readonly disabled?: boolean;
  readonly onRemove?: () => void;
}

/**
 * Work item chip on the team proposal card (TH-12): status-category icon, key,
 * title when a snapshot exists, an unknown-project warning badge, and a remove
 * button so dropped items are excluded on approval.
 */
export function ProposalWorkItemChip({ chip, disabled = false, onRemove }: ProposalWorkItemChipProps) {
  return (
    <span
      data-part="proposal-work-item-chip"
      data-item-key={chip.key}
      data-unknown-project={chip.unknownProject ? "true" : undefined}
      className={cn(
        "inline-flex max-w-full items-center gap-xs rounded-md border px-sm py-xxs text-small",
        chip.unknownProject ? "border-border bg-tone-warning-bg text-tone-warning-fg" : "border-border bg-surface text-fg",
      )}
    >
      <WorkItemStatusGlyph category={chip.statusCategory} />
      <span className="shrink-0 font-mono text-code-small text-fg">{chip.key}</span>
      {chip.title ? <span className="min-w-0 max-w-[16rem] truncate text-small text-fg-muted">{chip.title}</span> : null}
      {chip.unknownProject ? (
        <Badge variant="status" status="warning" icon={<AlertTriangle className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}>
          Unknown project
        </Badge>
      ) : null}
      {onRemove ? (
        <IconButton
          type="button"
          size="xs"
          variant="ghost"
          label={`Remove work item ${chip.key}`}
          icon={<X className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          disabled={disabled}
          onClick={onRemove}
        />
      ) : null}
    </span>
  );
}
