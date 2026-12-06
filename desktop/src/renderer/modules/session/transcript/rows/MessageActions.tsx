import { useEffect, useState } from "react";
import { IconButton, MORPH_ICONS, MorphingIcon, Tooltip } from "../../../../../kit";
import { cn } from "../../../../../kit/cn";
import { messageTime } from "./messageActionsModel";

/**
 * The line under a message: hover/focus actions (copy as markdown, the time with its full date) and,
 * on a completed assistant turn, the quiet turn footer. Actions fade in with the message's hover or
 * focus; the row keeps its height so nothing shifts. Touch screens always show them.
 */
export function MessageActions({
  text,
  createdAt,
  footer,
  align = "start",
}: {
  /** The message as markdown: what Copy puts on the clipboard. */
  readonly text: string;
  readonly createdAt: string;
  readonly footer?: string;
  readonly align?: "start" | "end";
}) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [copied]);
  const time = messageTime(createdAt);
  const canCopy = text !== "";
  if (!canCopy && !time && !footer) return null;

  return (
    <div data-part="message-actions" className={cn("flex min-h-[var(--control-xs)] flex-wrap items-center gap-sm", align === "end" && "justify-end")}>
      {time ? (
        <Tooltip content={time.full}>
          <button type="button" className="kit-focus-ring kit-tabular cursor-default rounded-xs px-xs text-caption text-fg-muted">
            <time dateTime={createdAt}>{time.label}</time>
          </button>
        </Tooltip>
      ) : null}
      {footer ? (
        <span data-part="turn-meta" className="kit-tabular text-caption text-fg-muted">
          {footer}
        </span>
      ) : null}
      {canCopy ? (
        <div
          data-part="message-actions-bar"
          className="flex items-center gap-xs opacity-60 transition-opacity duration-[var(--duration-snappy)] hover:opacity-100 group-focus-within/message:opacity-100 group-hover/message:opacity-100 pointer-coarse:opacity-100"
        >
          <IconButton
            size="xs"
            label={copied ? "Copied" : "Copy markdown"}
            icon={<MorphingIcon icon={copied ? MORPH_ICONS.check : MORPH_ICONS.copy} className={cn("size-3.5", copied && "text-status-success")} />}
            onClick={() => {
              navigator.clipboard
                .writeText(text)
                .then(() => setCopied(true))
                .catch(() => {});
            }}
          />
        </div>
      ) : null}
      <span aria-live="polite" className="sr-only">
        {copied ? "Copied" : ""}
      </span>
    </div>
  );
}
