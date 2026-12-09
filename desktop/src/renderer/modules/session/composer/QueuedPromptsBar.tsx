import { Paperclip, Pencil, X, Zap } from "lucide-react";
import { type QueuedPrompt, queuedPreviewLabel } from "./steerQueueModel";

export interface QueuedPromptsBarProps {
  readonly items: readonly QueuedPrompt[];
  readonly onSendNow?: (item: QueuedPrompt) => void;
  readonly sendNowDisabled?: boolean;
  readonly onEdit: (item: QueuedPrompt) => void;
  readonly onRemove: (id: string) => void;
}

/** Displays queued follow-up prompts waiting for the active turn to finish. */
export function QueuedPromptsBar({ items, onSendNow, sendNowDisabled = false, onEdit, onRemove }: QueuedPromptsBarProps) {
  if (items.length === 0) return null;
  return (
    <div data-part="composer-queued-list" className="flex flex-col gap-xs rounded-xl border border-border-subtle bg-surface-raised/80 px-md py-sm text-small">
      <div className="text-micro font-medium text-fg-muted">Queued ({items.length})</div>
      <ul className="flex flex-col gap-xs">
        {items.map((item) => (
          <li key={item.id} className="flex items-center gap-xs rounded-lg border border-border-subtle bg-surface-base px-sm py-xs">
            <span className="min-w-0 flex-1 truncate text-fg">{queuedPreviewLabel(item)}</span>
            {item.attachments.length > 0 ? (
              <span className="inline-flex shrink-0 items-center gap-1 text-micro text-fg-muted">
                <Paperclip className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
                {item.attachments.length}
              </span>
            ) : null}
            {onSendNow ? (
              <button
                type="button"
                aria-label="Send queued message now"
                title="Send now (steer)"
                disabled={sendNowDisabled}
                onClick={() => onSendNow(item)}
                className="kit-focus-ring inline-flex cursor-pointer items-center rounded p-1 text-icon-muted hover:text-fg disabled:cursor-not-allowed disabled:opacity-40"
              >
                <Zap className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
              </button>
            ) : null}
            <button
              type="button"
              aria-label="Edit queued message"
              title="Edit"
              onClick={() => onEdit(item)}
              className="kit-focus-ring inline-flex cursor-pointer items-center rounded p-1 text-icon-muted hover:text-fg"
            >
              <Pencil className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
            </button>
            <button
              type="button"
              aria-label="Remove queued message"
              title="Remove"
              onClick={() => onRemove(item.id)}
              className="kit-focus-ring inline-flex cursor-pointer items-center rounded p-1 text-icon-muted hover:text-fg"
            >
              <X className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
