import { Paperclip, Plus, X } from "lucide-react";
import { type ClipboardEvent, type DragEvent, type KeyboardEvent, type ReactNode, type Ref, type TextareaHTMLAttributes, useRef, useState } from "react";
import { Banner } from "./Banner";
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupTextarea } from "./input-group";
import { MORPH_ICONS, MorphingIcon } from "./MorphingIcon";

export interface ComposerAttachment {
  id: string;
  label: string;
  sizeLabel?: string;
  previewUrl?: string;
}

export interface PromptComposerProps {
  value: string;
  onValueChange: (value: string) => void;
  onSubmit: (value: string) => void;
  onStop?: () => void;
  onAttach?: () => void;
  onFilesAdded?: (files: readonly File[]) => void;
  accept?: string;
  onRemoveAttachment?: (id: string) => void;
  attachments?: readonly ComposerAttachment[];
  chipsSlot?: ReactNode;
  trailingSlot?: ReactNode;
  placeholder?: string;
  error?: string;
  /** A neutral note above the input (an effort reset by a model change); cleared by the owner. */
  notice?: string;
  /** A live status above the input (subagents running in the background); unlike a note it is a control the owner keeps up to date. */
  statusSlot?: ReactNode;
  streaming?: boolean;
  /** Allows submitting follow-up input (steer or queue) while `streaming` is true, showing Stop beside Send. */
  canSubmitWhileStreaming?: boolean;
  streamingSubmitLabel?: string;
  /** The first send is starting a session: the send button shows a spinner. */
  sending?: boolean;
  autoFocus?: boolean;
  /** Runs before Enter is handled; call `preventDefault` to take the key (prompt history uses it). */
  onTextKeyDown?: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  /** A floating panel anchored above the input (the slash command menu). */
  menuSlot?: ReactNode;
  /** ARIA attributes of the textarea for the panel in `menuSlot`. */
  textAria?: Pick<
    TextareaHTMLAttributes<HTMLTextAreaElement>,
    "role" | "aria-expanded" | "aria-controls" | "aria-activedescendant" | "aria-autocomplete" | "aria-haspopup"
  >;
  /** An IME composition started (`true`) or ended (`false`) in the textarea. */
  onComposingChange?: (composing: boolean) => void;
  /** The caret index after an edit, key, click or selection change; undefined while a range is selected. */
  onCaretChange?: (caret: number | undefined) => void;
  /** The textarea, for an owner that moves the caret. */
  textareaRef?: Ref<HTMLTextAreaElement>;
  disabled?: boolean;
  sendDisabled?: boolean;
  className?: string;
}

/** Enter sends, Shift+Enter adds a line, and nothing is sent while an IME composes (isComposing, or keyCode 229 on Telex and IBus). */
export function isSubmitKey(event: { key: string; shiftKey: boolean; keyCode: number; nativeEvent: { isComposing: boolean } }): boolean {
  return event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing && event.keyCode !== 229;
}

export function extractClipboardFiles(data: Pick<DataTransfer, "items"> | null | undefined): File[] {
  if (!data?.items) return [];
  const files: File[] = [];
  for (const item of Array.from(data.items)) {
    if (item.kind !== "file") continue;
    const file = item.getAsFile();
    if (file) files.push(file);
  }
  return files;
}

export function hasDraggedFiles(data: Pick<DataTransfer, "types"> | null | undefined): boolean {
  return Array.from(data?.types ?? []).includes("Files");
}

/**
 * The Prompt Input recipe on the shadcn input group: a form holding an input group, whose textarea grows to a
 * limit and then scrolls. The block-start addon is the attachments row, the block-end addon holds the attach
 * button, the chips and the send or stop button. Enter, IME and history handling are the app's own.
 */
export function PromptComposer({
  value,
  onValueChange,
  onSubmit,
  onStop,
  onAttach,
  onFilesAdded,
  accept,
  onRemoveAttachment,
  attachments = [],
  chipsSlot,
  trailingSlot,
  placeholder = "Ask Fugue to inspect, edit, or run a task...",
  error,
  notice,
  statusSlot,
  streaming = false,
  canSubmitWhileStreaming = false,
  streamingSubmitLabel,
  sending = false,
  autoFocus = false,
  onTextKeyDown,
  menuSlot,
  textAria,
  onComposingChange,
  onCaretChange,
  textareaRef,
  disabled = false,
  sendDisabled = false,
  className,
}: PromptComposerProps) {
  const canSend = !disabled && !sendDisabled && !sending && (value.trim().length > 0 || attachments.length > 0);
  const [dragging, setDragging] = useState(false);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const dragDepthRef = useRef(0);

  const submit = () => {
    if ((streaming && !canSubmitWhileStreaming) || !canSend) return;
    onSubmit(value);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    onTextKeyDown?.(event);
    if (event.defaultPrevented) return;
    if (isSubmitKey(event)) {
      event.preventDefault();
      submit();
    }
  };

  const reportCaret = (el: HTMLTextAreaElement) => onCaretChange?.(el.selectionStart === el.selectionEnd ? el.selectionStart : undefined);

  const handlePaste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    if (!onFilesAdded || disabled) return;
    const files = extractClipboardFiles(event.clipboardData);
    if (files.length === 0) return;
    if (event.clipboardData.getData("text/plain") === "") {
      event.preventDefault();
    }
    onFilesAdded(files);
  };

  const handleDragEnter = (event: DragEvent<HTMLFieldSetElement>) => {
    if (!onFilesAdded || disabled || !hasDraggedFiles(event.dataTransfer)) return;
    event.preventDefault();
    dragDepthRef.current += 1;
    setDragging(true);
  };

  const handleDragOver = (event: DragEvent<HTMLFieldSetElement>) => {
    if (!onFilesAdded || disabled || !hasDraggedFiles(event.dataTransfer)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
  };

  const handleDragLeave = (event: DragEvent<HTMLFieldSetElement>) => {
    if (!onFilesAdded || disabled || dragDepthRef.current <= 0) return;
    event.preventDefault();
    dragDepthRef.current -= 1;
    if (dragDepthRef.current === 0) setDragging(false);
  };

  const handleDrop = (event: DragEvent<HTMLFieldSetElement>) => {
    if (!onFilesAdded || disabled) return;
    const files = Array.from(event.dataTransfer?.files ?? []);
    dragDepthRef.current = 0;
    setDragging(false);
    if (files.length === 0) return;
    event.preventDefault();
    onFilesAdded(files);
  };

  const triggerAttach = () => {
    if (onAttach) {
      onAttach();
      return;
    }
    fileInputRef.current?.click();
  };

  return (
    <form
      className={`relative flex w-full flex-col gap-sm ${className ?? ""}`.trim()}
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      {menuSlot}
      {error ? <Banner kind="danger" message={error} /> : null}
      {notice && !error ? <Banner kind="info" message={notice} /> : null}
      {statusSlot}
      {onFilesAdded ? (
        <input
          ref={fileInputRef}
          type="file"
          multiple
          accept={accept}
          disabled={disabled}
          className="sr-only"
          aria-label="Choose attachment files"
          onChange={(event) => {
            const files = Array.from(event.target.files ?? []);
            if (files.length > 0) onFilesAdded(files);
            event.target.value = "";
          }}
        />
      ) : null}

      {/* The recipe fades a group that holds any disabled control; an empty prompt only disables Send, which must not fade the card. */}
      <InputGroup
        onDragEnter={handleDragEnter}
        onDragOver={handleDragOver}
        onDragLeave={handleDragLeave}
        onDrop={handleDrop}
        className={`relative rounded-xl border-border-subtle bg-surface-base has-disabled:bg-surface-base has-disabled:opacity-100 dark:has-disabled:bg-surface-base has-[[data-slot=input-group-control]:focus-visible]:border-focus-border has-[[data-slot=input-group-control]:focus-visible]:ring-1 ${dragging ? "border-focus-border ring-1 ring-focus-border" : ""} ${disabled ? "opacity-[var(--opacity-disabled)]" : ""}`.trim()}
      >
        {dragging ? (
          <div
            data-part="composer-drop-overlay"
            className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center rounded-xl bg-surface-base/90 text-small font-medium text-fg"
          >
            Drop files to attach
          </div>
        ) : null}
        {attachments.length > 0 ? (
          <InputGroupAddon align="block-start" data-part="composer-attachments" className="flex-wrap gap-xs px-lg pt-md pb-0">
            {attachments.map((item) => (
              <span
                key={item.id}
                className="inline-flex min-h-[var(--control-xs)] items-center gap-xs rounded-full border border-border-subtle bg-fill-soft px-md text-small font-normal text-fg"
              >
                {item.previewUrl ? (
                  <img src={item.previewUrl} alt={item.label} className="size-5 rounded-sm object-cover" />
                ) : (
                  <Paperclip className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />
                )}
                <span className="max-w-[200px] truncate">{item.label}</span>
                {item.sizeLabel ? <span className="text-micro text-fg-muted">{item.sizeLabel}</span> : null}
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
          </InputGroupAddon>
        ) : null}

        <InputGroupTextarea
          value={value}
          placeholder={placeholder}
          disabled={disabled}
          autoFocus={autoFocus}
          rows={1}
          ref={textareaRef}
          onChange={(event) => {
            onValueChange(event.target.value);
            reportCaret(event.target);
          }}
          onKeyDown={handleKeyDown}
          onKeyUp={(event) => reportCaret(event.currentTarget)}
          onClick={(event) => reportCaret(event.currentTarget)}
          onSelect={(event) => reportCaret(event.currentTarget)}
          onPaste={handlePaste}
          onCompositionStart={() => onComposingChange?.(true)}
          onCompositionEnd={() => onComposingChange?.(false)}
          {...textAria}
          className="max-h-[calc(8*1.45em+var(--space-lg))] min-h-[calc(2*1.45em)] overflow-y-auto focus-visible:outline-none px-lg pt-lg pb-0 font-sans text-body text-fg placeholder:text-placeholder md:text-body"
        />

        <InputGroupAddon align="block-end" className="gap-xs px-lg pt-xs pb-lg">
          {onAttach || onFilesAdded ? (
            <InputGroupButton size="icon-xs" aria-label="Attach file" title="Attach file" disabled={disabled} onClick={triggerAttach}>
              <Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
            </InputGroupButton>
          ) : null}
          <div data-part="composer-chip-row" className="flex min-w-0 flex-1 flex-wrap items-center gap-xs">
            {chipsSlot}
          </div>
          {trailingSlot}
          {streaming && canSubmitWhileStreaming ? (
            <div className="ml-auto flex items-center gap-xs">
              <InputGroupButton
                type="button"
                variant="secondary"
                size="icon-sm"
                className="rounded-full!"
                aria-label="Stop response"
                title="Stop"
                onClick={onStop}
              >
                <MorphingIcon icon={MORPH_ICONS.stop} className="size-[var(--icon-xs)] fill-current" />
              </InputGroupButton>
              <InputGroupButton
                type="submit"
                variant="primary"
                size="icon-sm"
                className="rounded-full!"
                aria-label={streamingSubmitLabel ?? "Send prompt"}
                title={streamingSubmitLabel ?? "Send (Enter)"}
                busy={sending}
                disabled={!canSend}
              >
                <MorphingIcon icon={MORPH_ICONS.send} className="size-[var(--icon-sm)]" />
              </InputGroupButton>
            </div>
          ) : (
            <InputGroupButton
              type={streaming ? "button" : "submit"}
              variant="primary"
              size="icon-sm"
              className="ml-auto rounded-full!"
              aria-label={streaming ? "Stop response" : "Send prompt"}
              title={streaming ? "Stop" : "Send (Enter)"}
              busy={!streaming && sending}
              disabled={streaming ? false : !canSend}
              onClick={streaming ? onStop : undefined}
            >
              <MorphingIcon
                icon={streaming ? MORPH_ICONS.stop : MORPH_ICONS.send}
                className={streaming ? "size-[var(--icon-xs)] fill-current" : "size-[var(--icon-sm)]"}
              />
            </InputGroupButton>
          )}
        </InputGroupAddon>
      </InputGroup>
    </form>
  );
}
