import { Paperclip, Plus, Send, Square, X } from "lucide-react";
import type { ReactNode } from "react";
import { Banner } from "./Banner";
import { cn } from "./cn";
import { IconButton } from "./IconButton";
import { TextArea } from "./TextArea";

export interface ComposerAttachment {
  id: string;
  label: string;
}

export interface PromptComposerProps {
  value: string;
  onValueChange: (value: string) => void;
  onSubmit: (value: string) => void;
  onStop?: () => void;
  onAttach?: () => void;
  onRemoveAttachment?: (id: string) => void;
  attachments?: readonly ComposerAttachment[];
  chipsSlot?: ReactNode;
  trailingSlot?: ReactNode;
  placeholder?: string;
  error?: string;
  streaming?: boolean;
  disabled?: boolean;
  sendDisabled?: boolean;
  className?: string;
}

/**
 * Unified rounded-xl composer card (ui/internal/appwin/composer): optional error banner above card,
 * attachments row, borderless enter-submits TextArea, and bottom toolbar with chips + Send/Stop action.
 */
export function PromptComposer({
  value,
  onValueChange,
  onSubmit,
  onStop,
  onAttach,
  onRemoveAttachment,
  attachments = [],
  chipsSlot,
  trailingSlot,
  placeholder = "Ask Fugue to inspect, edit, or run a task...",
  error,
  streaming = false,
  disabled = false,
  sendDisabled = false,
  className,
}: PromptComposerProps) {
  const canSend = !disabled && !sendDisabled && value.trim().length > 0;

  const handleSubmit = (next: string) => {
    if (streaming || !canSend) return;
    onSubmit(next);
  };

  return (
    <div className={cn("flex w-full flex-col gap-sm", className)}>
      {error ? <Banner kind="danger" message={error} /> : null}

      <div
        className={cn(
          "flex flex-col gap-sm rounded-xl border border-border-subtle bg-surface-base p-lg transition-colors",
          "duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
          "focus-within:outline-[var(--focus-stroke)] focus-within:outline-offset-[var(--focus-offset)] focus-within:outline-focus-border",
          disabled && "opacity-[var(--opacity-disabled)]",
        )}
      >
        {attachments.length > 0 ? (
          <div className="flex flex-wrap items-center gap-xs">
            {attachments.map((item) => (
              <span
                key={item.id}
                className="inline-flex min-h-[var(--control-xs)] items-center gap-xs rounded-full border border-border-subtle bg-fill-soft px-md text-small text-fg"
              >
                <Paperclip className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />
                <span className="max-w-[200px] truncate">{item.label}</span>
                {onRemoveAttachment ? (
                  <button
                    type="button"
                    aria-label={`Remove ${item.label}`}
                    onClick={() => onRemoveAttachment(item.id)}
                    className="kit-focus-ring inline-flex cursor-pointer items-center rounded-full text-icon-muted hover:text-fg"
                  >
                    <X className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
                  </button>
                ) : null}
              </span>
            ))}
          </div>
        ) : null}

        <TextArea
          borderless
          enterSubmits
          rows={2}
          maxRows={8}
          value={value}
          placeholder={placeholder}
          disabled={disabled}
          onValueChange={onValueChange}
          onSubmit={handleSubmit}
        />

        <div className="flex flex-wrap items-center justify-between gap-md pt-xxs">
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-xs">
            {onAttach ? (
              <IconButton
                size="sm"
                variant="ghost"
                label="Attach file"
                disabled={disabled}
                onClick={onAttach}
                icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              />
            ) : null}
            {chipsSlot}
          </div>

          <div className="flex shrink-0 items-center gap-sm">
            {trailingSlot}
            {streaming ? (
              <IconButton
                size="sm"
                variant="primary-round"
                label="Stop response"
                onClick={onStop}
                icon={<Square className="size-[var(--icon-xs)] fill-current" strokeWidth={1.5} aria-hidden />}
              />
            ) : (
              <IconButton
                size="sm"
                variant="primary-round"
                label="Send prompt"
                disabled={!canSend}
                onClick={() => handleSubmit(value)}
                icon={<Send className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              />
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
