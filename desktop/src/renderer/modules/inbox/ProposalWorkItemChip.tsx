import { AlertTriangle, CircleCheck, CircleDashed, CircleDot, Link2, Undo2, X } from "lucide-react";
import { Badge, Chip, cn, IconButton } from "../../../kit";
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

const STATUS_LABELS: Readonly<Record<WorkItemStatusCategoryVM, string>> = {
  todo: "To do",
  in_progress: "In progress",
  done: "Done",
};

export function WorkItemStatusGlyph({ category }: { readonly category: WorkItemStatusCategoryVM | "" }) {
  if (category === "") {
    return <Link2 className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />;
  }
  const Icon = STATUS_ICONS[category];
  const label = STATUS_LABELS[category];
  return (
    <span className="inline-flex shrink-0 items-center" title={label}>
      <Icon className={cn("size-[var(--icon-xs)] shrink-0", STATUS_TONES[category])} strokeWidth={1.5} aria-hidden />
      <span className="sr-only">{label}</span>
    </span>
  );
}

export interface ProposalWorkItemChipProps {
  readonly chip: WorkItemChipVM;
  readonly disabled?: boolean;
  readonly removed?: boolean;
  readonly onRemove?: () => void;
  readonly onUndo?: () => void;
}

/**
 * Work item chip on the team proposal card (TH-12): built on kit `Chip` with
 * status-category icon, key, title when a snapshot exists, an unknown-project
 * or cannot-link-yet warning badge, and a remove or undo button.
 */
export function ProposalWorkItemChip({ chip, disabled = false, removed = false, onRemove, onUndo }: ProposalWorkItemChipProps) {
  const trailingAction =
    removed && onUndo ? (
      <IconButton
        type="button"
        size="xs"
        variant="ghost"
        label={`Undo removal of work item ${chip.key}`}
        icon={<Undo2 className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
        disabled={disabled}
        onClick={onUndo}
      />
    ) : onRemove ? (
      <IconButton
        type="button"
        size="xs"
        variant="ghost"
        label={`Remove work item ${chip.key}`}
        icon={<X className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
        disabled={disabled}
        onClick={onRemove}
      />
    ) : undefined;

  const suffix =
    chip.title || chip.unknownProject || chip.unresolvable ? (
      <>
        {chip.title ? (
          <span title={chip.title} className={cn("min-w-0 max-w-[16rem] truncate text-small text-fg-muted", removed && "line-through opacity-60")}>
            {chip.title}
          </span>
        ) : null}
        {chip.unknownProject ? (
          <Badge
            variant="status"
            status="warning"
            className={removed ? "opacity-60" : undefined}
            icon={<AlertTriangle className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
          >
            Unknown project
          </Badge>
        ) : null}
        {chip.unresolvable ? (
          <Badge
            variant="status"
            status="warning"
            className={removed ? "opacity-60" : undefined}
            icon={<AlertTriangle className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
          >
            Cannot link yet
          </Badge>
        ) : null}
      </>
    ) : undefined;

  const glyph = <WorkItemStatusGlyph category={chip.statusCategory} />;

  return (
    <Chip
      readOnly
      code
      data-part="proposal-work-item-chip"
      data-item-key={chip.key}
      data-unknown-project={chip.unknownProject ? "true" : undefined}
      data-unresolvable={chip.unresolvable ? "true" : undefined}
      data-removed={removed ? "true" : undefined}
      icon={removed ? <span className="inline-flex shrink-0 items-center opacity-60">{glyph}</span> : glyph}
      label={chip.key}
      labelClassName={removed ? "line-through text-fg-muted opacity-60" : undefined}
      suffix={suffix}
      trailingAction={trailingAction}
      title={chip.title || chip.key}
      className="bg-surface border-border"
    />
  );
}
